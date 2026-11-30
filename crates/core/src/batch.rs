use crate::domain::{
    ensure_restored_structure, ensure_structure, is_content_owner, supply_defaults, valid_hash,
    validate_fields,
};
use crate::journal::{Bytes, FileChanges, conflict, current_hash, digest};
use crate::records::{
    active_children, describe_markdown, find_identity, invalid_field, persist_record, record_by_id,
    require_record, required_id, required_string,
};
use crate::templates::{Template, default_template, directory_template, template_by_version};
use crate::workspace::now;
use crate::{Error, Fields, Kind, Markdown, Record, Result, Workspace};
use rusqlite::{Connection, params};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Default)]
pub(crate) enum BodyBaseline {
    #[default]
    Omitted,
    Provided(Option<String>),
}

impl<'de> Deserialize<'de> for BodyBaseline {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        Option::<String>::deserialize(deserializer).map(Self::Provided)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    #[serde(default)]
    expect_workspace_revision: Option<i64>,
    operations: Vec<Mutation>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum AttachmentDisposition {
    MoveToParent,
    Unlink,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Mutation {
    Create {
        kind: Kind,
        id: Option<Uuid>,
        fields: Fields,
        body: Option<String>,
        #[serde(default)]
        unclassified: bool,
    },
    Update {
        id: Uuid,
        expect_revision: i64,
        #[serde(default)]
        fields: Fields,
        body: Option<String>,
        #[serde(default)]
        expect_body_hash: BodyBaseline,
    },
    Move {
        id: Uuid,
        expect_revision: i64,
        parent_id: Option<Uuid>,
        sort_order: Option<i64>,
        #[serde(default)]
        unclassified: bool,
    },
    Convert {
        id: Uuid,
        expect_revision: i64,
        role: String,
        migrate_to: Option<Uuid>,
        new_direction_title: Option<String>,
        template_id: Option<Uuid>,
        template_version: Option<u32>,
        #[serde(default)]
        unlink: Vec<Uuid>,
        #[serde(default)]
        confirmed: bool,
    },
    ApplyTemplate {
        id: Uuid,
        expect_revision: i64,
        template_id: Uuid,
        template_version: u32,
        #[serde(default)]
        confirmed: bool,
    },
    Archive {
        id: Uuid,
        expect_revision: i64,
        archived: bool,
    },
    Delete {
        id: Uuid,
        expect_revision: i64,
        #[serde(default)]
        confirmed: bool,
        #[serde(default)]
        attachment_disposition: Option<AttachmentDisposition>,
        #[serde(default)]
        attachment_usage_token: Option<String>,
        #[serde(default)]
        keep_children_unclassified: bool,
    },
    Restore {
        id: Uuid,
        expect_revision: i64,
        #[serde(default)]
        descendants: bool,
        #[serde(default)]
        parent_id: Option<Uuid>,
        #[serde(default)]
        to_root: bool,
        #[serde(default)]
        unclassified: bool,
        #[serde(default)]
        keep_in_trash_relation_id: Option<Uuid>,
    },
}

pub(crate) struct NewRecord {
    pub(crate) kind: Kind,
    pub(crate) id: Uuid,
    pub(crate) fields: Fields,
    pub(crate) body: Option<String>,
    pub(crate) instantiate: bool,
}

pub(crate) struct Editor<'a> {
    pub(crate) workspace: &'a Workspace,
    pub(crate) db: &'a Connection,
    pub(crate) files: &'a mut FileChanges,
    pub(crate) operation: Uuid,
    pub(crate) timestamp: String,
    pub(crate) source: &'a str,
    before: BTreeMap<Uuid, Option<Record>>,
}

impl<'a> Editor<'a> {
    pub(crate) fn new(
        workspace: &'a Workspace,
        db: &'a Connection,
        files: &'a mut FileChanges,
        operation: Uuid,
        source: &'a str,
    ) -> Self {
        Self {
            workspace,
            db,
            files,
            operation,
            timestamp: now(),
            source,
            before: BTreeMap::new(),
        }
    }

    pub(crate) fn check_baseline(&self, id: Uuid, expected: i64) -> Result<Record> {
        let record = require_record(self.db, id)?;
        let baseline = self
            .before
            .get(&id)
            .and_then(Option::as_ref)
            .unwrap_or(&record);
        if baseline.revision != expected {
            return Err(
                Error::new("REVISION_CONFLICT", "对象已修改，请重新读取后重试").with_details(
                    json!({"id": id, "expected": expected, "actual": baseline.revision}),
                ),
            );
        }
        Ok(record)
    }

    pub(crate) fn save(&mut self, mut next: Record, force: bool) -> Result<Record> {
        let current = record_by_id(self.db, next.id)?;
        if let Some(current) = &current {
            if current.kind != next.kind {
                return Err(Error::new("RECORD_KIND_MISMATCH", "对象类型不能改变"));
            }
            if current == &next && !force {
                return Ok(next);
            }
            if current.deleted_at.is_some() != next.deleted_at.is_some()
                && let Some(trash_path) = next.trashed_topic_body_path()
                && let Some((source, hash)) = next.body_path.as_ref().zip(next.body_hash.as_ref())
            {
                let destination = if next.deleted_at.is_some() {
                    trash_path
                } else {
                    next.kind
                        .body_path(next.id, next.scope_id.map(|id| (Kind::Topic, id)))?
                };
                if source != &destination {
                    self.files.relocate(
                        self.workspace,
                        source.clone(),
                        destination.clone(),
                        hash.clone(),
                    )?;
                    next.body_path = Some(destination);
                }
            }
        }
        let first = self.before.entry(next.id).or_insert(current);
        next.revision = first.as_ref().map_or(1, |record| record.revision + 1);
        next.updated_at.clone_from(&self.timestamp);
        persist_record(self.db, &next)?;
        Ok(next)
    }

    pub(crate) fn create(&mut self, input: NewRecord) -> Result<Record> {
        let NewRecord {
            kind,
            id,
            mut fields,
            body,
            instantiate,
        } = input;
        if record_by_id(self.db, id)?.is_some()
            || self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM template_versions WHERE id = ?1)
                    OR EXISTS(SELECT 1 FROM workspace_settings WHERE key = 'retired_record:' || ?1)",
                [id.to_string()],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Err(
                Error::new("DUPLICATE_ID", "对象 ID 已存在").with_details(json!({"id": id}))
            );
        }
        validate_fields(kind, &fields)?;
        supply_defaults(kind, &mut fields);
        let mut record = Record {
            id,
            kind,
            fields,
            scope_id: None,
            body_path: None,
            body_hash: None,
            revision: 1,
            created_at: self.timestamp.clone(),
            updated_at: self.timestamp.clone(),
            archived_at: None,
            deleted_at: None,
            delete_batch_id: None,
            source: self.source.to_owned(),
        };
        ensure_structure(self.db, &mut record)?;
        let template = if is_content_owner(kind) {
            let implicit_directory = kind == Kind::Category
                && ["content_template_id", "content_template_version"]
                    .iter()
                    .all(|key| record.fields.get(*key).is_none_or(Value::is_null));
            let template = if implicit_directory {
                directory_template(self.db)?
            } else {
                bound_template(self.db, &record)?
            };
            bind_template(&mut record, &template);
            Some(template)
        } else {
            None
        };
        if kind == Kind::Prompt && body.is_none() {
            return Err(invalid_field("body", "提示词必须提供 Markdown 正文"));
        }
        let links = crate::links::manual_links(self, kind, body.as_deref());
        if let Some(body) = body {
            self.set_markdown(&mut record, body, BodyBaseline::Provided(None))?;
        }
        let record = self.save(record, false)?;
        crate::links::link_registered(self, record.id, links)?;
        if let Some(template) = template.filter(|_| instantiate) {
            self.instantiate_sections(&record, &template)?;
        }
        self.touch_owner(&record)?;
        Ok(record)
    }

    pub(crate) fn update(
        &mut self,
        record: Record,
        fields: Fields,
        body: Option<String>,
        baseline: BodyBaseline,
    ) -> Result<Record> {
        self.update_with_markdown(record, fields, body.map(normalize_markdown), baseline)
    }

    pub(crate) fn restore_markdown(
        &mut self,
        record: Record,
        body: String,
        baseline: BodyBaseline,
    ) -> Result<Record> {
        self.update_with_markdown(record, Fields::new(), Some(body), baseline)
    }

    fn update_with_markdown(
        &mut self,
        mut record: Record,
        fields: Fields,
        body: Option<String>,
        baseline: BodyBaseline,
    ) -> Result<Record> {
        ensure_active(&record)?;
        if record.kind == Kind::Prompt && record.source == "builtin" {
            return Err(Error::new(
                "SYSTEM_TEMPLATE",
                "先复制内置提示词，再编辑自己的版本",
            ));
        }
        validate_fields(record.kind, &fields)?;
        if let Some(protected) = fields.keys().find(|key| !mutable_field(record.kind, key)) {
            return Err(invalid_field(
                protected,
                "该字段须通过相应的独立业务操作修改",
            ));
        }
        record.fields.extend(fields);
        ensure_structure(self.db, &mut record)?;
        let links = crate::links::manual_links(self, record.kind, body.as_deref());
        if let Some(body) = body {
            self.write_markdown(&mut record, body, baseline)?;
        }
        let changed = record != require_record(self.db, record.id)?;
        let saved = self.save(record, false)?;
        crate::links::link_registered(self, saved.id, links)?;
        if changed {
            self.touch_owner(&saved)?;
        }
        Ok(saved)
    }

    pub(crate) fn touch(&mut self, id: Uuid) -> Result<()> {
        if !self.before.contains_key(&id) {
            let record = require_record(self.db, id)?;
            self.save(record, true)?;
        }
        Ok(())
    }

    pub(crate) fn touch_owner(&mut self, record: &Record) -> Result<()> {
        let Some(owner) = record.scope_id.or(record.identifier("owner_id")?) else {
            return Ok(());
        };
        self.touch(owner)?;
        if record.kind == Kind::ReferenceEvidence {
            if let Some(link_owner) = require_record(self.db, owner)?.scope_id {
                self.touch(link_owner)?;
            }
        }
        Ok(())
    }

    pub(crate) fn instantiate_sections(
        &mut self,
        owner: &Record,
        template: &Template,
    ) -> Result<()> {
        let sections = template
            .definition
            .get("sections")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::new("INVALID_TEMPLATE", "内容模板没有有效的板块定义"))?;
        for (index, spec) in sections.iter().enumerate() {
            let definition = spec
                .as_object()
                .ok_or_else(|| Error::new("INVALID_TEMPLATE", "板块定义无效"))?;
            let key = required_string(definition, "key")?;
            if find_identity(self.db, Kind::Section, Some(owner.id), key)?.is_some() {
                continue;
            }
            let fields = json!({
                "owner_id": owner.id, "owner_type": owner.kind,
                "title": required_string(definition, "title")?, "key": key, "sort_order": index,
                "personal": definition.get("personal").and_then(Value::as_bool).unwrap_or(false),
            });
            let stable =
                crate::journal::derived_uuid(&[b"section", owner.id.as_bytes(), key.as_bytes()]);
            let id = if record_by_id(self.db, stable)?.is_none() {
                stable
            } else {
                Uuid::new_v4()
            };
            self.create(NewRecord {
                kind: Kind::Section,
                id,
                fields: into_fields(fields)?,
                body: None,
                instantiate: false,
            })?;
        }
        Ok(())
    }

    pub(crate) fn set_markdown(
        &mut self,
        record: &mut Record,
        text: String,
        baseline: BodyBaseline,
    ) -> Result<()> {
        self.write_markdown(record, normalize_markdown(text), baseline)
    }

    fn write_markdown(
        &mut self,
        record: &mut Record,
        text: String,
        baseline: BodyBaseline,
    ) -> Result<()> {
        let BodyBaseline::Provided(expected) = baseline else {
            return Err(invalid_field(
                "expect_body_hash",
                "写正文时需要提供基线，首次登记使用 null",
            ));
        };
        if expected.as_ref().is_some_and(|value| !valid_hash(value)) {
            return Err(invalid_field(
                "expect_body_hash",
                "须提供规范的 SHA-256 散列",
            ));
        }
        let owner = if record.kind == Kind::Section {
            let owner = require_record(self.db, required_id(&record.fields, "owner_id")?)?;
            Some((owner.kind, owner.id))
        } else {
            None
        };
        let path = record.kind.body_path(record.id, owner)?;
        let actual = self.files.expected_hash(self.workspace, &path)?;
        if expected != record.body_hash || expected != actual {
            return Err(conflict(&path, &expected, &actual));
        }
        if record
            .body_path
            .as_ref()
            .is_some_and(|existing| existing != &path)
        {
            return Err(Error::new(
                "WORKSPACE_CORRUPT",
                "正文登记路径与所有者不一致",
            ));
        }
        let hash = digest(text.as_bytes());
        if actual.as_deref() == Some(hash.as_str()) {
            return Ok(());
        }
        if matches!(record.kind, Kind::Section | Kind::Resource) {
            record
                .fields
                .insert("verification_status".into(), json!("unverified"));
        }
        if record.kind == Kind::Section
            && !text.strip_prefix('\u{feff}').unwrap_or(&text).is_empty()
            && record.fields.get("content_status") == Some(&json!("empty"))
        {
            record
                .fields
                .insert("content_status".into(), json!("draft"));
        }
        self.files
            .replace(path.clone(), actual, hash.clone(), Bytes::Utf8(text))?;
        record.body_path = Some(path);
        record.body_hash = Some(hash);
        Ok(())
    }

    pub(crate) fn move_record(
        &mut self,
        mut record: Record,
        parent_id: Option<Uuid>,
        sort: Option<i64>,
    ) -> Result<Record> {
        ensure_active(&record)?;
        let key = match record.kind {
            Kind::Category => "parent_id",
            Kind::Topic => "direction_id",
            Kind::AttachmentFolder => "parent_folder_id",
            _ => return Err(Error::new("INVALID_INPUT", "该对象类型不能移动")),
        };
        let previous = record.scope_id;
        record.fields.insert(key.into(), json!(parent_id));
        if let Some(sort) = sort {
            record.fields.insert("sort_order".into(), json!(sort));
        }
        ensure_structure(self.db, &mut record)?;
        if record.kind == Kind::Topic && previous != record.scope_id {
            for link in active_children(self.db, Kind::Relation, record.id)? {
                if link.fields.get("relation_type") == Some(&json!("secondary_direction"))
                    && link.identifier("to_id")? == record.scope_id
                {
                    return Err(Error::new(
                        "RELATION_CONFLICT",
                        "目标方向已有交叉关联，需要先解除该关联",
                    )
                    .with_details(json!({"relation_id": link.id})));
                }
            }
        }
        let saved = self.save(record, false)?;
        if let Some(previous) = previous.filter(|previous| Some(*previous) != saved.scope_id) {
            self.touch(previous)?;
        }
        self.touch_owner(&saved)?;
        Ok(saved)
    }

    pub(crate) fn soft_delete(&mut self, record: Record) -> Result<Vec<Record>> {
        ensure_active(&record)?;
        let mut queue = VecDeque::from([record]);
        let mut seen = HashSet::new();
        let mut results = Vec::new();
        while let Some(mut item) = queue.pop_front() {
            if !seen.insert(item.id) {
                continue;
            }
            let kinds: &[Kind] = match item.kind {
                Kind::Category => &[
                    Kind::Category,
                    Kind::Topic,
                    Kind::Section,
                    Kind::Evaluation,
                    Kind::AttachmentFolder,
                    Kind::Relation,
                ],
                Kind::Topic => &[
                    Kind::Section,
                    Kind::Evaluation,
                    Kind::AttachmentFolder,
                    Kind::Relation,
                ],
                Kind::Reference => &[Kind::Section, Kind::Relation],
                Kind::Section | Kind::Resource => &[Kind::Relation],
                Kind::Relation => &[Kind::ReferenceEvidence],
                Kind::AttachmentFolder => &[Kind::AttachmentFolder],
                _ => &[],
            };
            for &kind in kinds {
                queue.extend(active_children(self.db, kind, item.id)?);
            }
            if crate::domain::supports_attachments(item.kind) {
                let mut statement = self.db.prepare_cached(
                    "SELECT id FROM records WHERE kind='attachment_folder' AND deleted_at IS NULL
                       AND json_extract(fields,'$.owner_id')=?1
                       AND json_extract(fields,'$.parent_folder_id') IS NULL ORDER BY id",
                )?;
                let ids = statement
                    .query_map([item.id.to_string()], |row| row.get::<_, String>(0))?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                for id in ids {
                    queue.push_back(require_record(self.db, crate::diagnostics::parse_id(&id)?)?);
                }
            }
            item.deleted_at = Some(self.timestamp.clone());
            item.delete_batch_id = Some(self.operation);
            let saved = self.save(item, false)?;
            self.touch_owner(&saved)?;
            results.push(saved);
        }
        Ok(results)
    }

    fn delete_attachment_folder(
        &mut self,
        folder: Record,
        disposition: AttachmentDisposition,
    ) -> Result<Value> {
        if folder.kind != Kind::AttachmentFolder {
            return Err(Error::new(
                "INVALID_INPUT",
                "只能为附件文件夹指定附件处置方式",
            ));
        }
        let owner_id = required_id(&folder.fields, "owner_id")?;
        ensure_active(&require_record(self.db, owner_id)?)?;
        let parent = match (disposition, folder.scope_id) {
            (AttachmentDisposition::MoveToParent, Some(id)) => Some(
                crate::domain::attachment_link_folder(self.db, owner_id, id)?,
            ),
            _ => None,
        };
        let removed = self.soft_delete(folder)?;
        let folder_ids: HashSet<_> = removed.iter().map(|folder| folder.id).collect();
        let mut attachments = Vec::new();
        for mut link in active_children(self.db, Kind::Relation, owner_id)? {
            if link.fields.get("relation_type").and_then(Value::as_str) != Some("attachment_link") {
                continue;
            }
            let current_folder = link.identifier("folder_id")?;
            if !current_folder.is_some_and(|id| folder_ids.contains(&id)) {
                continue;
            }
            let attachment = require_record(self.db, required_id(&link.fields, "to_id")?)?;
            let title = link
                .fields
                .get("display_name_override")
                .and_then(Value::as_str)
                .unwrap_or_else(|| attachment.title());
            attachments.push(json!({
                "link_id":link.id, "id":attachment.id,"title":title,"folder_id":current_folder,
                "attachment_in_trash":attachment.deleted_at.is_some(),
            }));
            match disposition {
                AttachmentDisposition::MoveToParent => {
                    // The destination was validated above. Keep existing links to recoverable
                    // attachments, even when the attachment itself is currently in the trash.
                    link.fields.insert(
                        "folder_id".into(),
                        json!(parent.as_ref().map(|folder| folder.id)),
                    );
                    let saved = self.save(link, false)?;
                    self.touch_owner(&saved)?;
                }
                AttachmentDisposition::Unlink => {
                    self.soft_delete(link)?;
                }
            }
        }
        Ok(json!({
            "attachment_disposition":disposition, "folder_count":removed.len(),
            "attachments":attachments,"destination":parent.map(|folder| json!({"id":folder.id,"title":folder.title()})),
        }))
    }

    fn restore(
        &mut self,
        mut first: Record,
        descendants: bool,
        parent_id: Option<Uuid>,
        to_root: bool,
        unclassified: bool,
        mut keep_in_trash_relation_id: Option<Uuid>,
    ) -> Result<Vec<Record>> {
        let Some(delete_batch) = first.delete_batch_id else {
            return Err(Error::new("INVALID_INPUT", "此对象未在回收站中"));
        };
        if usize::from(to_root) + usize::from(unclassified) + usize::from(parent_id.is_some()) > 1 {
            return Err(Error::new("INVALID_INPUT", "恢复时只能选择一个目标位置"));
        }
        let parent_id = if unclassified {
            if crate::organize::is_unclassified_root(&first) {
                return Err(Error::new(
                    "INVALID_PARENT",
                    "请将未分类恢复到原位置，或指定其他位置",
                ));
            }
            Some(crate::organize::unclassified_destination(self, first.kind)?)
        } else {
            parent_id
        };
        if to_root || parent_id.is_some() {
            let parent_field = match first.kind {
                Kind::Category => "parent_id",
                Kind::Topic if !to_root => "direction_id",
                Kind::AttachmentFolder => "parent_folder_id",
                _ => return Err(Error::new("INVALID_PARENT", "该对象不能恢复到所选位置")),
            };
            first.fields.insert(parent_field.into(), json!(parent_id));
        }
        let relocated_topic =
            if first.kind == Kind::Topic && parent_id.is_some() && first.scope_id != parent_id {
                Some(first.id)
            } else {
                None
            };
        let mut queue = VecDeque::from([first]);
        let mut seen = HashSet::new();
        let mut restored = Vec::new();
        let mut deferred = Vec::new();
        while let Some(record) = queue.pop_front() {
            if !seen.insert(record.id) {
                continue;
            }
            if descendants || record.kind == Kind::Relation {
                let mut statement = self.db.prepare_cached(
                    "SELECT id FROM records WHERE scope_id = ?1 AND delete_batch_id = ?2 ORDER BY id",
                )?;
                let ids = statement
                    .query_map(
                        params![record.id.to_string(), delete_batch.to_string()],
                        |row| row.get::<_, String>(0),
                    )?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                for id in ids {
                    queue.push_back(require_record(
                        self.db,
                        Uuid::parse_str(&id)
                            .map_err(|_| Error::new("WORKSPACE_CORRUPT", "回收站记录的 ID 无效"))?,
                    )?);
                }
                if descendants && crate::domain::supports_attachments(record.kind) {
                    let mut folders = self.db.prepare_cached(
                        "SELECT id FROM records WHERE kind='attachment_folder' AND delete_batch_id=?1
                           AND json_extract(fields,'$.owner_id')=?2
                           AND json_extract(fields,'$.parent_folder_id') IS NULL ORDER BY id",
                    )?;
                    let ids = folders
                        .query_map(
                            params![delete_batch.to_string(), record.id.to_string()],
                            |row| row.get::<_, String>(0),
                        )?
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    for id in ids {
                        queue.push_back(require_record(
                            self.db,
                            crate::diagnostics::parse_id(&id)?,
                        )?);
                    }
                }
                if record.kind == Kind::AttachmentFolder {
                    let mut links = self.db.prepare_cached(
                        "SELECT id FROM records WHERE kind='relation' AND scope_id=?1
                           AND delete_batch_id=?2 AND json_extract(fields,'$.relation_type')='attachment_link'
                           AND json_extract(fields,'$.folder_id')=?3 ORDER BY id",
                    )?;
                    let ids = links
                        .query_map(
                            params![
                                required_id(&record.fields, "owner_id")?.to_string(),
                                delete_batch.to_string(),
                                record.id.to_string()
                            ],
                            |row| row.get::<_, String>(0),
                        )?
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    for id in ids {
                        queue.push_back(require_record(
                            self.db,
                            crate::diagnostics::parse_id(&id)?,
                        )?);
                    }
                }
            }
            if matches!(record.kind, Kind::Relation | Kind::ReferenceEvidence) {
                deferred.push(record);
                continue;
            }
            restored.push(self.restore_one(record, descendants)?);
        }
        deferred.sort_by_key(|record| record.kind == Kind::ReferenceEvidence);
        for record in deferred {
            if relocated_topic.is_some()
                && record.kind == Kind::Relation
                && record.scope_id == relocated_topic
                && record.fields.get("relation_type").and_then(Value::as_str)
                    == Some("secondary_direction")
                && record.identifier("to_id")? == parent_id
            {
                if keep_in_trash_relation_id == Some(record.id) {
                    keep_in_trash_relation_id = None;
                    continue;
                }
                return Err(Error::new(
                    "RESTORE_DIRECTION_CONFLICT",
                    "该方向原先已有交叉关联。请选择其他方向，或将这条关联留在回收站后恢复选题。",
                )
                .with_details(json!({"relation_id":record.id, "target_direction_id":parent_id})));
            }
            restored.push(self.restore_one(record, descendants)?);
        }
        if keep_in_trash_relation_id.is_some() {
            return Err(Error::new("PLAN_STALE", "恢复时的关联已变化，请重新核对"));
        }
        Ok(restored)
    }

    fn restore_one(&mut self, mut record: Record, descendants: bool) -> Result<Record> {
        if !descendants && is_content_owner(record.kind) {
            if let Some(evaluation) = record.identifier("current_evaluation_id")? {
                if require_record(self.db, evaluation)?.deleted_at.is_some() {
                    record
                        .fields
                        .insert("current_evaluation_id".into(), Value::Null);
                }
            }
        }
        record.deleted_at = None;
        record.delete_batch_id = None;
        ensure_restored_structure(self.db, &mut record)?;
        let record = self.save(record, false)?;
        self.touch_owner(&record)?;
        Ok(record)
    }

    pub(crate) fn finish(self) -> Result<Vec<Value>> {
        self.finish_observed(|_, _| Ok(()))
    }

    pub(crate) fn finish_observed(
        self,
        mut observe: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<Vec<Value>> {
        // The transaction receipt is finalized after the editor has recorded its changes.
        // Preview transactions without a receipt simply leave this update with no matching row.
        self.db.execute(
            "UPDATE committed_operations SET result_json = json_set(result_json, '$.operation_source', ?2)
             WHERE operation_id = ?1",
            params![self.operation.to_string(), self.source],
        )?;
        let total = self.before.len();
        let mut changes = Vec::with_capacity(total);
        let maintain_index = total > 0 && crate::queries::search_index_available(self.db)?;
        for (processed, (id, before)) in self.before.into_iter().enumerate() {
            observe(processed, total)?;
            let after = require_record(self.db, id)?;
            let mut saved_body = None;
            if let Some(original) = &before {
                if original.body_hash != after.body_hash && self.source != "external_edit" {
                    if let (Some(path), Some(hash)) = (&original.body_path, &original.body_hash) {
                        let old = self.workspace.resolve(path)?;
                        if current_hash(&old)?.as_ref() == Some(hash) {
                            let destination = format!("history/{}/{id}.md", self.operation);
                            self.files.replace(
                                destination.clone(),
                                None,
                                hash.clone(),
                                Bytes::File(old),
                            )?;
                            saved_body = Some(destination);
                        }
                    }
                }
            }
            self.db.execute(
                "INSERT INTO change_entries (operation_id, record_id, before_json, after_json, before_body_path)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    self.operation.to_string(),
                    id.to_string(),
                    before.as_ref().map(serde_json::to_string).transpose()?,
                    serde_json::to_string(&after)?,
                    saved_body,
                ],
            )?;
            if maintain_index {
                let refresh_body = before.as_ref().is_none_or(|record| {
                    record.body_hash != after.body_hash || record.deleted_at.is_some()
                });
                crate::queries::index_record(
                    self.db,
                    self.workspace,
                    self.files,
                    &after,
                    refresh_body,
                )?;
            }
            changes.push(json!({
                "id": id, "kind": after.kind, "title": after.title(),
                "previous_revision": before.as_ref().map(|record| record.revision),
                "revision": after.revision,
                "deleted": after.deleted_at.is_some(),
            }));
        }
        observe(total, total)?;
        Ok(changes)
    }

    pub(crate) fn effects(&self) -> Result<Vec<(Option<Record>, Record)>> {
        self.before
            .iter()
            .map(|(id, before)| Ok((before.clone(), require_record(self.db, *id)?)))
            .collect()
    }
}

fn normalize_markdown(text: String) -> String {
    text.strip_prefix('\u{feff}')
        .map(str::to_owned)
        .unwrap_or(text)
}

pub(crate) fn ensure_active(record: &Record) -> Result<()> {
    if record.deleted_at.is_some() {
        return Err(Error::new("RECORD_DELETED", "该对象在回收站中"));
    }
    Ok(())
}

pub(crate) fn bound_template(connection: &Connection, record: &Record) -> Result<Template> {
    let id = record.identifier("content_template_id")?;
    let version = record
        .fields
        .get("content_template_version")
        .and_then(Value::as_u64)
        .map(|value| value as u32);
    match (id, version) {
        (None, None) => default_template(connection, record.role(), "content"),
        (Some(id), Some(version)) => {
            let template = template_by_version(connection, id, version)?
                .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "找不到所选内容模板版本"))?;
            if template.kind != "content"
                || !template
                    .applicable_to
                    .iter()
                    .any(|role| role == record.role())
            {
                return Err(Error::new("INVALID_TEMPLATE", "模板不适用于此对象类型"));
            }
            Ok(template)
        }
        _ => Err(Error::new(
            "INVALID_TEMPLATE",
            "内容模板须明确指定 ID 和版本",
        )),
    }
}

pub(crate) fn bind_template(record: &mut Record, template: &Template) {
    record
        .fields
        .insert("content_template_id".into(), json!(template.id));
    record
        .fields
        .insert("content_template_version".into(), json!(template.version));
}

pub(crate) fn into_fields(value: Value) -> Result<Fields> {
    match value {
        Value::Object(fields) => Ok(fields),
        _ => Err(Error::new("INVALID_INPUT", "对象字段必须为 JSON 对象")),
    }
}

pub(crate) fn mutable_field(kind: Kind, key: &str) -> bool {
    let structural = [
        "current_evaluation_id",
        "content_template_id",
        "content_template_version",
        "owner_id",
        "owner_type",
        "parent_id",
        "direction_id",
        "parent_folder_id",
        "role",
        "key",
        "from_id",
        "from_type",
        "to_id",
        "to_type",
        "relation_type",
        "relation_id",
        "sha256",
        "size_bytes",
    ];
    kind != Kind::Evaluation && !structural.contains(&key)
}

fn execute_batch(editor: &mut Editor<'_>, batch: Batch, preview: bool) -> Result<Vec<Value>> {
    let current: i64 = editor.db.query_row(
        "SELECT revision FROM workspace_meta WHERE singleton = 1",
        [],
        |row| row.get(0),
    )?;
    if batch
        .expect_workspace_revision
        .is_some_and(|revision| revision != current)
    {
        return Err(
            Error::new("PLAN_STALE", "工作区在预览后已修改，请重新预览").with_details(
                json!({"expected": batch.expect_workspace_revision, "actual": current}),
            ),
        );
    }
    if batch.operations.is_empty() {
        return Err(Error::new("INVALID_INPUT", "批次没有操作"));
    }
    batch
        .operations
        .into_iter()
        .map(|operation| {
            let value = match operation {
                Mutation::Create {
                    kind,
                    id,
                    mut fields,
                    body,
                    unclassified,
                } => {
                    if fields.contains_key("current_evaluation_id") || kind == Kind::Attachment {
                        return Err(Error::new("INVALID_INPUT", "请使用对应的评分或附件操作"));
                    }
                    if unclassified {
                        let field = match kind {
                            Kind::Topic => "direction_id",
                            Kind::Category => "parent_id",
                            _ => return Err(Error::new("INVALID_TARGET", "未分类只接收分类、方向或具体选题")),
                        };
                        if fields.get(field).is_some_and(|value| !value.is_null()) {
                            return Err(Error::new("INVALID_TARGET", "请选择指定位置或未分类"));
                        }
                        fields.insert(field.into(), json!(crate::organize::unclassified_destination(editor, kind)?));
                    }
                    json!(editor.create(NewRecord {
                        kind,
                        id: id.unwrap_or_else(Uuid::new_v4),
                        fields,
                        body,
                        instantiate: true
                    })?)
                }
                Mutation::Update {
                    id,
                    expect_revision,
                    fields,
                    body,
                    expect_body_hash,
                } => {
                    let record = editor.check_baseline(id, expect_revision)?;
                    json!(editor.update(record, fields, body, expect_body_hash)?)
                }
                Mutation::Move {
                    id,
                    expect_revision,
                    parent_id,
                    sort_order,
                    unclassified,
                } => {
                    let record = editor.check_baseline(id, expect_revision)?;
                    let parent_id = if unclassified {
                        if parent_id.is_some() {
                            return Err(Error::new("INVALID_TARGET", "请选择指定位置或未分类"));
                        }
                        Some(crate::organize::unclassified_destination(editor, record.kind)?)
                    } else {
                        parent_id
                    };
                    json!(editor.move_record(record, parent_id, sort_order)?)
                }
                Mutation::Convert {
                    id,
                    expect_revision,
                    role,
                    migrate_to,
                    new_direction_title,
                    template_id,
                    template_version,
                    unlink,
                    confirmed,
                } => {
                    if !preview && (!confirmed || batch.expect_workspace_revision.is_none()) {
                        return Err(Error::new(
                            "CONFIRMATION_REQUIRED",
                            "转换角色需要预览和确认工作区修订",
                        ));
                    }
                    let record = editor.check_baseline(id, expect_revision)?;
                    crate::organize::convert(
                        editor,
                        record,
                        &role,
                        crate::organize::Conversion {
                            migrate_to,
                            new_direction_title,
                            template_id,
                            template_version,
                            unlink,
                        },
                    )?
                }
                Mutation::ApplyTemplate {
                    id,
                    expect_revision,
                    template_id,
                    template_version,
                    confirmed,
                } => {
                    if !preview && (!confirmed || batch.expect_workspace_revision.is_none()) {
                        return Err(Error::new(
                            "CONFIRMATION_REQUIRED",
                            "应用内容模板需要先预览影响",
                        ));
                    }
                    let record = editor.check_baseline(id, expect_revision)?;
                    crate::organize::apply_template(editor, record, template_id, template_version)?
                }
                Mutation::Archive {
                    id,
                    expect_revision,
                    archived,
                } => {
                    let mut record = editor.check_baseline(id, expect_revision)?;
                    ensure_active(&record)?;
                    if archived != record.archived_at.is_some() {
                        record.archived_at = archived.then(|| editor.timestamp.clone());
                    }
                    json!(editor.save(record, false)?)
                }
                Mutation::Delete {
                    id,
                    expect_revision,
                    confirmed,
                    attachment_disposition,
                    attachment_usage_token,
                    keep_children_unclassified,
                } => {
                    if !preview && (!confirmed || batch.expect_workspace_revision.is_none()) {
                        return Err(Error::new(
                            "CONFIRMATION_REQUIRED",
                            "先预览删除影响，再确认并提交该工作区修订",
                        ));
                    }
                    let record = editor.check_baseline(id, expect_revision)?;
                    if keep_children_unclassified {
                        if attachment_disposition.is_some() {
                            return Err(Error::new("INVALID_TARGET", "请为附件文件夹选择附件处置方式"));
                        }
                        crate::organize::keep_children_unclassified(editor, &record)?;
                    }
                    if let Some(disposition) = attachment_disposition {
                        editor.delete_attachment_folder(record, disposition)?
                    } else if record.kind == Kind::Attachment {
                        if !preview && attachment_usage_token.is_none() {
                            return Err(Error::new("CONFIRMATION_REQUIRED", "请先核对附件的引用清单"));
                        }
                        let usage = crate::attachment_usage::scan(editor.workspace, editor.db, editor.files, &record)?;
                        let token = usage.token(editor.db)?;
                        if !preview && attachment_usage_token.as_ref() != Some(&token) {
                            return Err(Error::new("PLAN_STALE", "附件引用清单已发生变化，请重新预览"));
                        }
                        json!({"attachment_usage":usage,"attachment_usage_token":token,"deleted_records":editor.soft_delete(record)?})
                    } else {
                        json!(editor.soft_delete(record)?)
                    }
                }
                Mutation::Restore {
                    id,
                    expect_revision,
                    descendants,
                    parent_id,
                    to_root,
                    unclassified,
                    keep_in_trash_relation_id,
                } => {
                    let record = editor.check_baseline(id, expect_revision)?;
                    json!(editor.restore(record, descendants, parent_id, to_root, unclassified, keep_in_trash_relation_id)?)
                }
            };
            Ok(value)
        })
        .collect()
}

fn parse_batch(request: Value) -> Result<Batch> {
    serde_json::from_value(request)
        .map_err(|error| Error::new("INVALID_INPUT", format!("批次格式无效：{error}")))
}

impl Workspace {
    pub(crate) fn preview_tree_move(
        &self,
        request: crate::tree_edit::TreeMoveRequest,
    ) -> Result<Value> {
        let plan = self.read(|db, _| crate::tree_edit::plan_tree_move(db, &request))?;
        let preview = self.preview_batch(plan.batch)?;
        Ok(
            json!({"plan":plan.token,"affected":plan.affected,"inherited_count":plan.inherited_count,
            "workspace_revision":preview["workspace_revision"],"changes":preview["changes"]}),
        )
    }

    pub(crate) fn apply_tree_move(
        &self,
        operation: Uuid,
        request: crate::tree_edit::TreeMoveRequest,
        token: String,
        expect_revision: i64,
    ) -> Result<Value> {
        self.write_transaction(
            operation,
            &json!({"tree_move":request,"plan":token,"revision":expect_revision}),
            |db, files| {
                let revision: i64 = db.query_row(
                    "SELECT revision FROM workspace_meta WHERE singleton=1",
                    [],
                    |row| row.get(0),
                )?;
                if revision != expect_revision {
                    return Err(Error::new("PLAN_STALE", "工作区已修改，请重新预览移动"));
                }
                let plan = crate::tree_edit::plan_tree_move(db, &request)?;
                if plan.token != token {
                    return Err(Error::new("PLAN_STALE", "移动对象或位置已变化，请重新预览"));
                }
                let mut editor = Editor::new(self, db, files, operation, "manual");
                let results = execute_batch(&mut editor, parse_batch(plan.batch)?, false)?;
                let changes = editor.finish()?;
                Ok((
                    !changes.is_empty(),
                    json!({"results":results,"changes":changes}),
                ))
            },
        )
    }

    pub fn apply_batch(&self, operation: Uuid, request: Value) -> Result<Value> {
        let batch = parse_batch(request.clone())?;
        self.write_transaction(operation, &json!({"batch": request}), |db, files| {
            let mut editor = Editor::new(self, db, files, operation, "manual");
            let results = execute_batch(&mut editor, batch, false)?;
            let changes = editor.finish()?;
            Ok((
                !changes.is_empty(),
                json!({"results": results, "changes": changes}),
            ))
        })
    }

    pub fn preview_batch(&self, request: Value) -> Result<Value> {
        let batch = parse_batch(request)?;
        self.read(|db, manifest| {
            let mut preview_db = Connection::open_in_memory()?;
            {
                let backup = rusqlite::backup::Backup::new(db, &mut preview_db)?;
                backup.run_to_completion(256, Duration::ZERO, None)?;
            }
            let revision: i64 = preview_db.query_row(
                "SELECT revision FROM workspace_meta WHERE singleton = 1",
                [],
                |row| row.get(0),
            )?;
            let tx = preview_db.transaction()?;
            let mut files = FileChanges::default();
            let mut editor = Editor::new(self, &tx, &mut files, Uuid::new_v4(), "manual");
            let results = execute_batch(&mut editor, batch, true)?;
            let changes = editor.finish()?;
            Ok(json!({
                "workspace_id": manifest.workspace_id, "workspace_revision": revision,
                "results": results, "changes": changes,
            }))
        })
    }

    pub fn register_external_markdown(&self, id: Uuid) -> Result<Markdown> {
        let previous = self.markdown(id)?;
        if previous.state != "external_edit" {
            return Ok(previous);
        }
        self.apply_external_edits(vec![id])?;
        self.markdown(id)
    }

    pub(crate) fn unregistered_body_path(
        &self,
        db: &Connection,
        record: &Record,
    ) -> Result<Option<String>> {
        if !matches!(record.kind, Kind::Section | Kind::Resource)
            || record.deleted_at.is_some()
            || record.body_path.is_some()
            || record.body_hash.is_some()
        {
            return Ok(None);
        }
        let owner = if record.kind == Kind::Section {
            let owner = require_record(db, required_id(&record.fields, "owner_id")?)?;
            ensure_active(&owner)?;
            Some((owner.kind, owner.id))
        } else {
            None
        };
        let path = record.kind.body_path(record.id, owner)?;
        if self.resolve(&path)?.is_file() {
            return Ok(Some(path));
        }
        Ok(None)
    }

    pub(crate) fn review_unregistered_body(
        &self,
        id: Uuid,
        kind: Kind,
    ) -> Result<serde_json::Value> {
        self.read(|db, _| {
            let record = require_record(db, id)?;
            let (path, hash, text) = self.read_unregistered_body(db, &record, kind)?;
            Ok(json!({"path":path,"sha256":hash,"revision":record.revision,"body":text}))
        })
    }

    fn read_unregistered_body(
        &self,
        db: &Connection,
        record: &Record,
        kind: Kind,
    ) -> Result<(String, String, String)> {
        if record.kind != kind {
            return Err(Error::new("RECORD_KIND_MISMATCH", "对象类型与命令不符"));
        }
        let path = self
            .unregistered_body_path(db, record)?
            .ok_or_else(|| Error::new("BODY_NOT_ADOPTABLE", "预定路径没有可登记的未纳管正文"))?;
        let bytes = std::fs::read(self.resolve(&path)?)?;
        let hash = digest(&bytes);
        let text = String::from_utf8(bytes)
            .map_err(|_| Error::new("INVALID_UTF8", "磁盘正文无法作为 UTF-8 Markdown 读取"))?;
        Ok((path, hash, text))
    }

    pub(crate) fn adopt_unregistered_body(
        &self,
        operation: Uuid,
        id: Uuid,
        kind: Kind,
        revision: i64,
        expected: &str,
    ) -> Result<Value> {
        if !valid_hash(expected) {
            return Err(invalid_field("sha256", "须提供已核对的正文 SHA-256"));
        }
        self.write_transaction(
            operation,
            &json!({"adopt_body":id,"kind":kind,"revision":revision,"sha256":expected}),
            |db, files| {
                let mut editor = Editor::new(self, db, files, operation, "manual");
                let mut record = editor.check_baseline(id, revision)?;
                let (path, hash, text) = self.read_unregistered_body(db, &record, kind)?;
                if hash != expected {
                    return Err(Error::new("BODY_CONFLICT", "磁盘正文已变化，请重新核对"));
                }
                editor.files.observe(path.clone(), Some(hash.clone()));
                record.body_path = Some(path);
                record.body_hash = Some(hash);
                record
                    .fields
                    .insert("verification_status".into(), json!("unverified"));
                if kind == Kind::Section
                    && record.fields.get("content_status") == Some(&json!("empty"))
                    && !text.strip_prefix('\u{feff}').unwrap_or(&text).is_empty()
                {
                    record
                        .fields
                        .insert("content_status".into(), json!("draft"));
                }
                let saved = editor.save(record, false)?;
                editor.touch_owner(&saved)?;
                let changes = editor.finish()?;
                Ok((
                    true,
                    json!({"record":saved,"changes":changes,"adopted_body":id}),
                ))
            },
        )
    }

    pub fn synchronize_markdown(&self) -> Result<usize> {
        self.synchronize_markdown_observed(|_, _| Ok(()))
    }

    pub(crate) fn synchronize_markdown_observed(
        &self,
        observe: impl Fn(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        let files = self.read(|db, _| crate::diagnostics::editable_body_files(db))?;
        let total = files.len();
        let mut candidates = Vec::new();
        // Only the list is read under the workspace lock. Recheck candidates against
        // current records before registering any changes from the disk scan.
        for (index, file) in files.into_iter().enumerate() {
            observe(index, total)?;
            let Some(id) = file.record else { continue };
            let path = self.resolve(&file.path)?;
            if current_hash(&path)?.is_some_and(|hash| hash != file.hash) {
                candidates.push(id);
            }
        }
        observe(total, total)?;
        if candidates.is_empty() {
            return Ok(0);
        }
        let changed = self.read(|db, _| {
            let mut changed = Vec::new();
            for id in candidates {
                if let Some(record) = record_by_id(db, id)?
                    && record.deleted_at.is_none()
                    && record.source != "builtin"
                    && describe_markdown(self, record)?.state == "external_edit"
                {
                    changed.push(id);
                }
            }
            Ok(changed)
        })?;
        if changed.is_empty() {
            return Ok(0);
        }
        self.apply_external_edits(changed)
    }

    pub fn synchronize_markdown_paths(
        &self,
        paths: &std::collections::BTreeSet<String>,
    ) -> Result<Vec<Uuid>> {
        let ids=self.read(|db,_|{
            let mut statement=db.prepare_cached("SELECT id FROM records WHERE body_path=?1 AND deleted_at IS NULL AND source!='builtin'")?;
            let mut changed=Vec::new();
            for relative in paths {
                if !(relative.starts_with("content/")||relative.starts_with("prompts/"))||!relative.ends_with(".md"){continue;}
                let raw=statement.query_map([relative],|row|row.get::<_,String>(0))?;
                for id in raw{
                    let id=crate::diagnostics::parse_id(&id?)?;
                    if describe_markdown(self,require_record(db,id)?)?.state=="external_edit"{changed.push(id);}
                }
            }
            Ok(changed)
        })?;
        if !ids.is_empty() {
            self.apply_external_edits(ids.clone())?;
        }
        Ok(ids)
    }

    fn apply_external_edits(&self, ids: Vec<Uuid>) -> Result<usize> {
        let operation = Uuid::new_v4();
        let applied =
            self.write_transaction(operation, &json!({"external_edits": ids}), |db, files| {
                let mut editor = Editor::new(self, db, files, operation, "external_edit");
                let mut count = 0;
                for id in ids {
                    let Some(record) = record_by_id(db, id)? else {
                        continue;
                    };
                    if record.deleted_at.is_some() || record.source == "builtin" {
                        continue;
                    }
                    let markdown = describe_markdown(self, record)?;
                    if markdown.state != "external_edit" {
                        continue;
                    }
                    let mut record = markdown.record;
                    let path = record
                        .body_path
                        .clone()
                        .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "正文没有登记路径"))?;
                    editor.files.observe(path, markdown.actual_hash.clone());
                    record.body_hash = markdown.actual_hash;
                    record.source = "external_edit".into();
                    if matches!(record.kind, Kind::Section | Kind::Resource) {
                        record
                            .fields
                            .insert("verification_status".into(), json!("unverified"));
                    }
                    if record.kind == Kind::Section
                        && record.fields.get("content_status") == Some(&json!("empty"))
                        && markdown.body.is_some_and(|body| !body.is_empty())
                    {
                        record
                            .fields
                            .insert("content_status".into(), json!("draft"));
                    }
                    let record = editor.save(record, false)?;
                    editor.touch_owner(&record)?;
                    count += 1;
                }
                let changes = editor.finish()?;
                Ok((
                    !changes.is_empty(),
                    json!({"changes":changes,"count":count}),
                ))
            })?;
        Ok(applied["data"]["count"].as_u64().unwrap_or_default() as usize)
    }
}

#[cfg(test)]
mod markdown_scan_tests {
    use super::*;

    #[test]
    fn workspace_save_during_disk_scan_is_not_registered_as_an_external_edit() {
        let temporary = tempfile::tempdir().unwrap();
        let workspace = Workspace::create(temporary.path().join("workspace"), "正文扫描").unwrap();
        let direction = Uuid::new_v4();
        let section = Uuid::new_v4();
        workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
            {"action":"create","id":direction,"kind":"category","fields":{"title":"研究方向","role":"direction"}},
            {"action":"create","id":section,"kind":"section","fields":{"owner_id":direction,"owner_type":"category",
                "key":"overview","title":"概述"},"body":"旧正文"}
        ]})).unwrap();
        let original = workspace.record(section).unwrap();
        let saved = std::cell::Cell::new(false);
        let registered = workspace
            .synchronize_markdown_observed(|_, _| {
                if !saved.replace(true) {
                    workspace.apply_batch(
                        Uuid::new_v4(),
                        json!({"operations":[
                            {"action":"update","id":section,"expect_revision":original.revision,
                                "expect_body_hash":original.body_hash,"body":"应用保存的新正文"}
                        ]}),
                    )?;
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(registered, 0);
        let body = workspace.markdown(section).unwrap();
        assert_eq!(body.body.as_deref(), Some("应用保存的新正文"));
        assert_eq!(body.record.revision, original.revision + 1);
        assert_ne!(body.record.source, "external_edit");

        let path = workspace.root().join(body.record.body_path.unwrap());
        std::fs::write(path, "外部编辑的新正文").unwrap();
        assert_eq!(workspace.synchronize_markdown().unwrap(), 1);
        let body = workspace.markdown(section).unwrap();
        assert_eq!(body.body.as_deref(), Some("外部编辑的新正文"));
        assert_eq!(body.record.source, "external_edit");
    }
}

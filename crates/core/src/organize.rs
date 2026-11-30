use crate::batch::{Editor, NewRecord, bind_template, bound_template, ensure_active, into_fields};
use crate::diagnostics::parse_id;
use crate::domain::{ensure_structure, is_content_owner};
use crate::journal::derived_uuid;
use crate::records::{active_children, find_identity, normalize, require_record, required_string};
use crate::templates::{
    DIRECTORY_TEMPLATE_ID, Template, default_template, directory_template, equivalent_template,
    persist_template, template_by_version,
};
use crate::{Error, Kind, Record, Result, Workspace};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

const UNCLASSIFIED_TITLE: &str = "未分类";

pub(crate) fn is_unclassified_root(record: &Record) -> bool {
    record.kind == Kind::Category
        && record.scope_id.is_none()
        && record.role() == "branch"
        && normalize(record.title()) == UNCLASSIFIED_TITLE
}

pub(crate) fn unclassified_destination(editor: &mut Editor<'_>, kind: Kind) -> Result<Uuid> {
    unclassified_destination_with_ids(editor, kind, Uuid::new_v4(), Uuid::new_v4())
}

pub(crate) fn unclassified_destination_with_ids(
    editor: &mut Editor<'_>,
    kind: Kind,
    root_id: Uuid,
    direction_id: Uuid,
) -> Result<Uuid> {
    if !matches!(kind, Kind::Category | Kind::Topic) {
        return Err(Error::new(
            "INVALID_TARGET",
            "未分类只接收分类、方向或具体选题",
        ));
    }
    let root = staging_category(editor, UNCLASSIFIED_TITLE, "branch", None, root_id)?;
    match kind {
        Kind::Topic => {
            staging_category(editor, "待归类选题", "direction", Some(root), direction_id)
        }
        _ => Ok(root),
    }
}

pub(crate) fn existing_unclassified_destination(
    db: &Connection,
    kind: Kind,
) -> Result<Option<Uuid>> {
    if !matches!(kind, Kind::Category | Kind::Topic) {
        return Err(Error::new(
            "INVALID_TARGET",
            "未分类只接收分类、方向或具体选题",
        ));
    }
    let Some(root) = find_staging_category(db, UNCLASSIFIED_TITLE, "branch", None)? else {
        return Ok(None);
    };
    if kind == Kind::Category {
        return Ok(Some(root.id));
    }
    Ok(
        find_staging_category(db, "待归类选题", "direction", Some(root.id))?
            .map(|record| record.id),
    )
}

fn find_staging_category(
    db: &Connection,
    title: &str,
    role: &str,
    parent_id: Option<Uuid>,
) -> Result<Option<Record>> {
    let existing = find_identity(db, Kind::Category, parent_id, &normalize(title))?;
    if existing
        .as_ref()
        .is_some_and(|record| record.role() != role)
    {
        return Err(Error::new(
            "UNCLASSIFIED_NAME_CONFLICT",
            format!("「{title}」已有同名节点且类型不匹配，请先改名或移动"),
        ));
    }
    Ok(existing)
}

fn staging_category(
    editor: &mut Editor<'_>,
    title: &str,
    role: &str,
    parent_id: Option<Uuid>,
    id: Uuid,
) -> Result<Uuid> {
    if let Some(mut existing) = find_staging_category(editor.db, title, role, parent_id)? {
        if existing.archived_at.is_some() {
            existing.archived_at = None;
            existing = editor.save(existing, false)?;
        }
        return Ok(existing.id);
    }
    Ok(editor
        .create(NewRecord {
            kind: Kind::Category,
            id,
            fields: into_fields(json!({"title":title,"role":role,"parent_id":parent_id}))?,
            body: None,
            instantiate: false,
        })?
        .id)
}

pub(crate) fn keep_children_unclassified(editor: &mut Editor<'_>, owner: &Record) -> Result<()> {
    ensure_active(owner)?;
    if owner.kind != Kind::Category {
        return Err(Error::new(
            "INVALID_TARGET",
            "只有分类和方向可以保留下属节点",
        ));
    }
    let kind = if owner.role() == "branch" {
        Kind::Category
    } else {
        Kind::Topic
    };
    let children = active_children(editor.db, kind, owner.id)?;
    if children.is_empty() {
        return Ok(());
    }
    let destination = unclassified_destination(editor, kind)?;
    if destination == owner.id {
        return Err(Error::new(
            "INVALID_TARGET",
            "请先移走未分类中要保留的节点，再删除此节点",
        ));
    }
    for child in children {
        if find_identity(
            editor.db,
            kind,
            Some(destination),
            &normalize(child.title()),
        )?
        .is_some()
        {
            return Err(Error::new(
                "UNCLASSIFIED_NAME_CONFLICT",
                format!(
                    "未分类中已有同名节点「{}」，请先改名或移动其中一个",
                    child.title()
                ),
            ));
        }
        editor.move_record(child, Some(destination), None)?;
    }
    Ok(())
}

pub(crate) struct Conversion {
    pub(crate) migrate_to: Option<Uuid>,
    pub(crate) new_direction_title: Option<String>,
    pub(crate) template_id: Option<Uuid>,
    pub(crate) template_version: Option<u32>,
    pub(crate) unlink: Vec<Uuid>,
}

pub(crate) fn convert(
    editor: &mut Editor<'_>,
    mut owner: Record,
    role: &str,
    options: Conversion,
) -> Result<Value> {
    ensure_active(&owner)?;
    if owner.kind != Kind::Category || !matches!(role, "branch" | "direction") {
        return Err(Error::new("INVALID_ROLE", "请选择普通分类或选题方向"));
    }
    if owner.role() == role {
        return Ok(json!({"record":owner,"moved_topics":[],"relations":[]}));
    }
    let before = progress(editor.db, &owner)?;
    let children: Vec<_> = children_of(
        editor.db,
        owner.id,
        if role == "branch" {
            Kind::Topic
        } else {
            Kind::Category
        },
    )?;
    if role == "direction" && !children.is_empty() {
        return Err(
            Error::new("ROLE_CONFLICT", "请先处理现有和可恢复的子分类").with_details(
                json!({"children":children.iter().map(|item|item.id).collect::<Vec<_>>()}),
            ),
        );
    }
    let target_requested = options.migrate_to.is_some() || options.new_direction_title.is_some();
    if (options.migrate_to.is_some() && options.new_direction_title.is_some())
        || (role == "direction" && target_requested)
    {
        return Err(Error::new("INVALID_INPUT", "请选择唯一且适用的迁移方向"));
    }
    if role == "branch" && !children.is_empty() && !target_requested {
        return Err(Error::new(
            "MIGRATION_TARGET_REQUIRED",
            "选择迁移方向后，直属选题和待恢复选题将一起迁移",
        )
        .with_details(json!({"topics":children.iter().map(|item|item.id).collect::<Vec<_>>()})));
    }
    owner.fields.insert("role".into(), json!(role));
    owner
        .fields
        .insert("current_evaluation_id".into(), Value::Null);
    let template = match (options.template_id, options.template_version) {
        (Some(id), Some(version)) => available_template(editor.db, id, version, role)?,
        (None, None) if owner.identifier("content_template_id")? == Some(DIRECTORY_TEMPLATE_ID) => {
            directory_template(editor.db)?
        }
        (None, None) => default_template(editor.db, role, "content")?,
        _ => return Err(Error::new("INVALID_TEMPLATE", "请选择确切的模板 ID 和版本")),
    };
    bind_template(&mut owner, &template);
    ensure_structure(editor.db, &mut owner)?;
    let owner = editor.save(owner, false)?;
    let mut moved = Vec::new();
    if !children.is_empty() {
        let target = if let Some(id) = options.migrate_to {
            let direction = require_record(editor.db, id)?;
            if direction.id == owner.id || direction.role() != "direction" {
                return Err(Error::new("INVALID_PARENT", "迁移目标必须为其他选题方向"));
            }
            editor.move_record(direction, Some(owner.id), None)?
        } else {
            let title = options
                .new_direction_title
                .as_deref()
                .ok_or_else(|| Error::new("MIGRATION_TARGET_REQUIRED", "请提供新方向名称"))?;
            let id = derived_uuid(&[
                b"converted-direction",
                owner.id.as_bytes(),
                crate::records::normalize(title).as_bytes(),
            ]);
            editor.create(NewRecord {
                kind: Kind::Category,
                id,
                fields: into_fields(
                    json!({"title":title,"role":"direction","parent_id":owner.id}),
                )?,
                body: None,
                instantiate: true,
            })?
        };
        for mut topic in children {
            for edge in active_children(editor.db, Kind::Relation, topic.id)? {
                if edge.fields.get("relation_type") == Some(&json!("secondary_direction"))
                    && edge.identifier("to_id")? == Some(target.id)
                {
                    if !options.unlink.contains(&edge.id) {
                        return Err(Error::new("RELATION_CONFLICT","迁移目标已经是此选题的交叉方向")
                            .with_details(json!({"relation_id":edge.id,"topic_id":topic.id,"target_id":target.id})));
                    }
                    editor.soft_delete(edge)?;
                }
            }
            topic.fields.insert("direction_id".into(), json!(target.id));
            ensure_structure(editor.db, &mut topic)?;
            let topic = editor.save(topic, false)?;
            editor.touch_owner(&topic)?;
            moved.push(topic.id);
        }
    }
    let mut relation_changes = Vec::new();
    let old_relation = if role == "branch" {
        "secondary_direction"
    } else {
        "secondary_category"
    };
    let new_relation = if role == "branch" {
        "secondary_category"
    } else {
        "secondary_direction"
    };
    for mut relation in cross_references(editor.db, owner.id, old_relation)? {
        if options.unlink.contains(&relation.id) {
            let id = relation.id;
            if relation.deleted_at.is_some() {
                relation.delete_batch_id = Some(editor.operation);
                editor.save(relation, false)?;
            } else {
                editor.soft_delete(relation)?;
            }
            relation_changes.push(json!({"id":id,"action":"unlink"}));
            continue;
        }
        let from = relation
            .scope_id
            .ok_or_else(|| Error::new("ORPHAN_RELATION", "交叉关联缺少选题端点"))?;
        let topic = require_record(editor.db, from)?;
        if topic.kind != Kind::Topic || (role == "direction" && topic.scope_id == Some(owner.id)) {
            return Err(Error::new(
                "RELATION_CONFLICT",
                "转换后的交叉关联与选题真实归属重复或不符",
            )
            .with_details(json!({"relation_id":relation.id,"topic_id":from})));
        }
        relation
            .fields
            .insert("relation_type".into(), json!(new_relation));
        let changed = editor.save(relation, false)?;
        editor.touch_owner(&changed)?;
        relation_changes.push(json!({"id":changed.id,"from":old_relation,"to":new_relation,"recoverable_endpoint":topic.deleted_at.is_some()}));
    }
    editor.instantiate_sections(&owner, &template)?;
    Ok(
        json!({"record":owner,"moved_topics":moved,"relations":relation_changes,
        "progress_before":before,"progress_after":progress(editor.db,&owner)?}),
    )
}

pub(crate) fn apply_template(
    editor: &mut Editor<'_>,
    mut owner: Record,
    id: Uuid,
    version: u32,
) -> Result<Value> {
    ensure_active(&owner)?;
    if !is_content_owner(owner.kind) {
        return Err(Error::new("INVALID_TEMPLATE", "请选择可绑定内容模板的对象"));
    }
    let before = progress(editor.db, &owner)?;
    let template = available_template(editor.db, id, version, owner.role())?;
    bind_template(&mut owner, &template);
    let owner = editor.save(owner, false)?;
    let mut updated = Vec::new();
    let definition = template.definition["sections"]
        .as_array()
        .ok_or_else(|| Error::new("INVALID_TEMPLATE", "内容模板缺少板块定义"))?;
    for (index, spec) in definition.iter().enumerate() {
        let key = spec["key"]
            .as_str()
            .ok_or_else(|| Error::new("INVALID_TEMPLATE", "板块定义缺少键"))?;
        if let Some(mut section) = find_identity(editor.db, Kind::Section, Some(owner.id), key)? {
            apply_section_metadata(&mut section, spec, index);
            updated.push(editor.save(section, false)?.id);
        }
    }
    editor.instantiate_sections(&owner, &template)?;
    Ok(
        json!({"owner":owner.id,"template":template,"matched":updated,"progress_before":before,"progress_after":progress(editor.db,&owner)?}),
    )
}

fn apply_section_metadata(section: &mut Record, spec: &Value, index: usize) {
    section.fields.insert("title".into(), spec["title"].clone());
    section.fields.insert("sort_order".into(), json!(index));
    // Existing personal notes stay personal even if the new template changes its default.
    if spec["personal"] == Value::Bool(true) {
        section.fields.insert("personal".into(), Value::Bool(true));
    }
}

fn available_template(db: &Connection, id: Uuid, version: u32, role: &str) -> Result<Template> {
    let template = template_by_version(db, id, version)?
        .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "内容模板版本不存在"))?;
    if template.kind != "content" || !template.applicable_to.iter().any(|current| current == role) {
        return Err(Error::new("INVALID_TEMPLATE", "所选模板版本不适用于对象"));
    }
    Ok(template)
}

fn children_of(db: &Connection, id: Uuid, kind: Kind) -> Result<Vec<Record>> {
    let mut statement =
        db.prepare_cached("SELECT id FROM records WHERE kind=?1 AND scope_id=?2 ORDER BY id")?;
    let ids = statement.query_map(params![kind.name(), id.to_string()], |row| {
        row.get::<_, String>(0)
    })?;
    ids.map(|id| require_record(db, parse_id(&id?)?)).collect()
}

fn cross_references(db: &Connection, id: Uuid, kind: &str) -> Result<Vec<Record>> {
    let mut statement=db.prepare_cached(
        "SELECT link.id FROM records link WHERE link.kind='relation'
         AND (link.deleted_at IS NULL OR EXISTS (
             SELECT 1 FROM records owner WHERE owner.id=link.scope_id AND owner.deleted_at IS NOT NULL
               AND owner.delete_batch_id=link.delete_batch_id
         ))
         AND json_extract(link.fields,'$.to_id')=?1 AND json_extract(link.fields,'$.relation_type')=?2 ORDER BY link.id"
    )?;
    let ids = statement.query_map(params![id.to_string(), kind], |row| row.get::<_, String>(0))?;
    ids.map(|id| require_record(db, parse_id(&id?)?)).collect()
}

pub(crate) fn progress(db: &Connection, record: &Record) -> Result<Value> {
    let template = bound_template(db, record)?;
    Ok(template_progress(
        &template,
        &active_children(db, Kind::Section, record.id)?,
    ))
}

fn template_progress(template: &Template, sections: &[Record]) -> Value {
    let mut tracked: HashSet<_> = template.definition["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            item["tracked"] == Value::Bool(true) && item["personal"] != Value::Bool(true)
        })
        .filter_map(|item| item["key"].as_str())
        .collect();
    let mut organized = 0;
    for section in sections {
        if let Some(key) = section.fields.get("key").and_then(Value::as_str) {
            if section.fields.get("personal") == Some(&Value::Bool(true)) {
                tracked.remove(key);
            } else if tracked.contains(key)
                && section.fields.get("content_status") == Some(&json!("organized"))
            {
                organized += 1;
            }
        }
    }
    let total = tracked.len();
    let ratio = (total > 0).then(|| organized as f64 / total as f64);
    json!({"tracked":total,"organized":organized,"ratio":ratio,"template_id":template.id,"version":template.version})
}

impl Workspace {
    pub(crate) fn preview_content_template(
        &self,
        owner: Uuid,
        id: Uuid,
        version: u32,
    ) -> Result<Value> {
        self.read(|db, _| {
            let owner = require_record(db, owner)?;
            ensure_active(&owner)?;
            if !is_content_owner(owner.kind) {
                return Err(Error::new("INVALID_TEMPLATE", "请选择可绑定内容模板的对象"));
            }
            let current = bound_template(db, &owner)?;
            let template = available_template(db, id, version, owner.role())?;
            let specs = template.definition["sections"].as_array()
                .ok_or_else(|| Error::new("INVALID_TEMPLATE", "内容模板缺少板块定义"))?;
            let sections = active_children(db, Kind::Section, owner.id)?;
            let before = template_progress(&current, &sections);
            let mut existing = sections.into_iter().map(|section| {
                Ok((required_string(&section.fields, "key")?.to_owned(), section))
            }).collect::<Result<std::collections::BTreeMap<_, _>>>()?;
            let mut rows = Vec::new();
            let mut updated = Vec::new();
            for (index, spec) in specs.iter().enumerate() {
                let key = spec["key"].as_str().ok_or_else(|| Error::new("INVALID_TEMPLATE", "板块定义缺少键"))?;
                if let Some(mut section) = existing.remove(key) {
                    let previous = section.fields.clone();
                    apply_section_metadata(&mut section, spec, index);
                    let state = if previous == section.fields { "unchanged" } else { "updated" };
                    rows.push(json!({"key":key,"title":section.title(),"action":state,
                        "previous_title":previous["title"],"order_changed":previous["sort_order"]!=section.fields["sort_order"],
                        "personal_changed":previous["personal"]!=section.fields["personal"],"archived":section.archived_at.is_some()}));
                    updated.push(section);
                } else {
                    rows.push(json!({"key":key,"title":spec["title"],"action":"created"}));
                }
            }
            for (key, section) in existing {
                rows.push(json!({"key":key,"title":section.title(),"action":"kept","archived":section.archived_at.is_some()}));
                updated.push(section);
            }
            let after = template_progress(&template, &updated);
            let revision: i64 = db.query_row("SELECT revision FROM workspace_meta WHERE singleton=1", [], |row| row.get(0))?;
            Ok(json!({"workspace_revision":revision,"owner_revision":owner.revision,
                "current_template":{"title":current.title,"version":current.version},
                "sections":rows,"progress_before":before,"progress_after":after}))
        })
    }

    pub fn content_progress(&self, id: Uuid) -> Result<Value> {
        self.read(|db, _| {
            let owner = require_record(db, id)?;
            if !is_content_owner(owner.kind) {
                return Err(Error::new("INVALID_TEMPLATE", "该对象没有内容模板"));
            }
            progress(db, &owner)
        })
    }

    pub fn create_template_version(&self, operation: Uuid, template: Template) -> Result<Value> {
        if template.builtin {
            return Err(Error::new(
                "INVALID_TEMPLATE",
                "用户模板必须使用独立版本和标识",
            ));
        }
        self.write_transaction(operation, &json!({"template":template}), |db, _| {
            let existing = template_by_version(db, template.id, template.version)?;
            if let Some(existing) = existing {
                if equivalent_template(&existing, &template)
                    && existing.title == template.title
                    && existing.description == template.description
                {
                    return Ok((false, json!(existing)));
                }
                return Err(Error::new("TEMPLATE_CONFLICT", "既有模板版本不可覆盖"));
            }
            let builtin: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM template_versions WHERE id=?1 AND builtin=1)",
                [template.id.to_string()],
                |row| row.get(0),
            )?;
            if builtin {
                return Err(Error::new(
                    "SYSTEM_TEMPLATE",
                    "请复制内置模板并为副本创建版本",
                ));
            }
            persist_template(db, &template)?;
            Ok((true, json!(template)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_moves_topics_binds_the_new_template_and_clears_the_current_score_atomically() {
        for (phase, committed) in [
            ("before_database_commit", false),
            ("after_database_commit", true),
        ] {
            let temporary = tempfile::tempdir().unwrap();
            let workspace =
                Workspace::create(temporary.path().join("角色转换"), "转换验收").unwrap();
            let source = Uuid::new_v4();
            let target = Uuid::new_v4();
            let parent_branch = Uuid::new_v4();
            let child_branch = Uuid::new_v4();
            let topic = Uuid::new_v4();
            let archived_topic = Uuid::new_v4();
            let archived_edge = Uuid::new_v4();
            let conflicting_edge = Uuid::new_v4();
            let evaluation = Uuid::new_v4();
            let branch_template = workspace
                .templates()
                .unwrap()
                .into_iter()
                .find(|template| template.kind == "content" && template.applicable_to == ["branch"])
                .unwrap();
            let snapshot_id = Uuid::new_v4();
            workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
                {"action":"create","kind":"category","id":source,"fields":{"title":"来源方向","role":"direction"}},
                {"action":"create","kind":"category","id":target,"fields":{"title":"迁移目标方向","role":"direction"}},
                {"action":"create","kind":"category","id":parent_branch,"fields":{"title":"上级分类","role":"branch"}},
                {"action":"create","kind":"category","id":child_branch,"fields":{"title":"下级分类","role":"branch","parent_id":parent_branch}},
                {"action":"create","kind":"topic","id":topic,"fields":{"title":"直属选题","direction_id":source}},
                {"action":"create","kind":"topic","id":archived_topic,"fields":{"title":"归档选题","direction_id":target}},
                {"action":"create","kind":"relation","id":archived_edge,"fields":{"from_id":archived_topic,"from_type":"topic",
                 "to_id":source,"to_type":"category","relation_type":"secondary_direction","note":"归档方向关联"}},
                {"action":"create","kind":"relation","id":conflicting_edge,"fields":{"from_id":topic,"from_type":"topic",
                 "to_id":target,"to_type":"category","relation_type":"secondary_direction"}},
                {"action":"create","kind":"evaluation","id":evaluation,"fields":{"owner_id":source,"owner_type":"category",
                 "owner_role_at_evaluation":"direction","template_snapshot":{"template_id":snapshot_id,"version":1,"title":"来源评分",
                  "dimensions":[{"key":"impact","title":"影响","min":0,"max":10,"weight":1,"direction":"higher_better","anchors":{}}]},
                  "scores":[{"dimension_key":"impact","value":8}]}}
            ]})).unwrap();
            workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"archive","id":archived_topic,
                "expect_revision":workspace.record(archived_topic).unwrap().revision,"archived":true}]})).unwrap();
            workspace
                .select_evaluation(
                    Uuid::new_v4(),
                    source,
                    workspace.record(source).unwrap().revision,
                    Some(evaluation),
                )
                .unwrap();
            let original_source = workspace.record(source).unwrap();
            let original_target = workspace.record(target).unwrap();
            let original_topic = workspace.record(topic).unwrap();
            let original_evaluation = workspace.record(evaluation).unwrap();
            let original_link = workspace.record(archived_edge).unwrap();
            let convert = |unlink: Value, confirmed| {
                json!({"operations":[
                    {"action":"convert","id":source,"expect_revision":original_source.revision,"role":"branch","migrate_to":target,
                     "template_id":branch_template.id,"template_version":branch_template.version,"unlink":unlink,"confirmed":confirmed}
                ]})
            };
            assert_eq!(
                workspace
                    .preview_batch(convert(json!([]), false))
                    .unwrap_err()
                    .code,
                "RELATION_CONFLICT"
            );
            let preview = workspace
                .preview_batch(convert(json!([conflicting_edge]), false))
                .unwrap();
            assert_eq!(preview["results"][0]["moved_topics"], json!([topic]));
            assert_eq!(
                preview["results"][0]["relations"][0]["id"],
                json!(archived_edge)
            );
            assert_eq!(workspace.record(source).unwrap(), original_source);
            let operation = Uuid::new_v4();
            let mut request = convert(json!([conflicting_edge]), true);
            request["expect_workspace_revision"] = preview["workspace_revision"].clone();
            crate::journal::inject_failure(phase);
            assert_eq!(
                workspace
                    .apply_batch(operation, request.clone())
                    .unwrap_err()
                    .code,
                "INJECTED_FAILURE"
            );
            let root = workspace.root().to_path_buf();
            drop(workspace);
            let workspace = Workspace::open(root).unwrap();
            assert!(workspace.doctor().unwrap().healthy);
            assert_eq!(
                workspace.operation_status(operation).unwrap().is_some(),
                committed
            );
            if !committed {
                assert_eq!(workspace.record(source).unwrap(), original_source);
                assert_eq!(workspace.record(target).unwrap(), original_target);
                assert_eq!(workspace.record(topic).unwrap(), original_topic);
                assert_eq!(workspace.record(archived_edge).unwrap(), original_link);
                assert!(
                    workspace
                        .record(conflicting_edge)
                        .unwrap()
                        .deleted_at
                        .is_none()
                );
                workspace.apply_batch(operation, request).unwrap();
            }
            let branch = workspace.record(source).unwrap();
            assert_eq!(branch.role(), "branch");
            assert_eq!(branch.fields["current_evaluation_id"], Value::Null);
            assert_eq!(
                branch.fields["content_template_id"],
                json!(branch_template.id)
            );
            assert_eq!(
                branch.fields["content_template_version"],
                json!(branch_template.version)
            );
            assert_eq!(workspace.record(target).unwrap().scope_id, Some(source));
            assert_eq!(workspace.record(topic).unwrap().scope_id, Some(target));
            assert_eq!(workspace.record(evaluation).unwrap(), original_evaluation);
            assert_eq!(
                workspace.evaluation_score(evaluation).unwrap().score,
                Some(8.0)
            );
            let converted_edge = workspace.record(archived_edge).unwrap();
            assert_eq!(converted_edge.fields["relation_type"], "secondary_category");
            assert_eq!(converted_edge.fields["note"], "归档方向关联");
            let removed = workspace.record(conflicting_edge).unwrap();
            let restore = json!({"operations":[{"action":"restore","id":removed.id,"expect_revision":removed.revision}]});
            assert_eq!(
                workspace
                    .apply_batch(Uuid::new_v4(), restore)
                    .unwrap_err()
                    .code,
                "INVALID_RELATION"
            );
            assert_eq!(workspace.record(removed.id).unwrap(), removed);
            let cycle = json!({"operations":[{"action":"move","id":parent_branch,"expect_revision":workspace.record(parent_branch).unwrap().revision,"parent_id":child_branch}]});
            assert_eq!(
                workspace.preview_batch(cycle).unwrap_err().code,
                "TREE_CYCLE"
            );
            let invalid_parent = json!({"operations":[{"action":"move","id":topic,"expect_revision":workspace.record(topic).unwrap().revision,"parent_id":source}]});
            assert_eq!(
                workspace.preview_batch(invalid_parent).unwrap_err().code,
                "INVALID_PARENT"
            );
            assert!(workspace.doctor().unwrap().healthy);
        }
    }
}

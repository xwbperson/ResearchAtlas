use crate::assets::outside_workspace;
use crate::batch::{Editor, bound_template, ensure_active};
use crate::evaluation::score_snapshot;
use crate::journal::digest;
use crate::paths::durable_rename;
use crate::records::{active_children, describe_markdown, matching_reference, require_record};
use crate::templates::{Template, default_template, directory_definition, template_by_version};
use crate::workspace::now;
use crate::{Error, Fields, Kind, Record, Result, Workspace};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use uuid::Uuid;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const TARGET_RESEARCH_FIELDS: &[&str] = &["title_en", "summary", "keywords", "research_as_of"];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TaskOptions {
    pub target_id: Uuid,
    #[serde(default = "default_task_name")]
    pub task_type: String,
    #[serde(default)]
    pub create_topics: bool,
    #[serde(default)]
    pub create_directions: bool,
    #[serde(default)]
    pub topic_limit: Option<u32>,
    #[serde(default)]
    pub topic_markdown: bool,
    #[serde(default)]
    pub include_references: bool,
    #[serde(default)]
    pub include_reference_attachments: bool,
    #[serde(default)]
    pub include_resources: bool,
    #[serde(default)]
    pub include_evaluations: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub score_templates: BTreeMap<String, TemplateBinding>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub update_target_fields: BTreeSet<String>,
    #[serde(default)]
    pub update_sections: BTreeSet<Uuid>,
    #[serde(default)]
    pub context_sections: BTreeSet<Uuid>,
    #[serde(default)]
    pub read_only_refs: BTreeSet<Uuid>,
    #[serde(default)]
    pub include_constraints: bool,
}

fn default_task_name() -> String {
    "方向调研".into()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Target {
    pub(crate) id: Uuid,
    kind: Kind,
    role: String,
    title: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct CreateRule {
    kind: Kind,
    owner_scope: BTreeSet<String>,
    fields: BTreeSet<String>,
    relation_types: BTreeSet<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct UpdateRule {
    fields: BTreeSet<String>,
    allow_body: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Baseline {
    kind: Kind,
    revision: i64,
    body_hash: Option<String>,
    owner_id: Option<Uuid>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct TaskScope {
    create_rules: Vec<CreateRule>,
    update_rules: BTreeMap<Uuid, UpdateRule>,
    read_only_refs: BTreeSet<Uuid>,
    template_choices: BTreeMap<String, TemplateBinding>,
    allow_reference_reuse: bool,
    topic_limit: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TemplateBinding {
    pub id: Uuid,
    pub version: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ContextEntry {
    path: String,
    size_bytes: usize,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TaskPayload {
    task_format_version: u32,
    pub task_id: Uuid,
    pub workspace_id: Uuid,
    pub(crate) target: Target,
    scope: TaskScope,
    baseline: BTreeMap<Uuid, Baseline>,
    created_at: String,
    context_files: Vec<ContextEntry>,
    task_type: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ResearchTask {
    pub payload: TaskPayload,
    pub payload_hash: String,
    pub prompt: String,
    pub status: String,
    pub output_status: String,
    pub output_path: Option<String>,
    pub returns: Vec<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskHistoryQuery {
    query: Option<String>,
    status: Option<String>,
    cursor: Option<Uuid>,
    limit: Option<u32>,
}

#[derive(Serialize)]
struct TaskHistoryRow {
    task_id: Uuid,
    target_title: String,
    task_type: String,
    created_at: String,
    status: String,
    return_count: i64,
}

#[derive(Serialize)]
pub(crate) struct TaskHistoryPage {
    items: Vec<TaskHistoryRow>,
    next_cursor: Option<Uuid>,
}

struct PreparedTask {
    payload: TaskPayload,
    prompt: String,
    context: BTreeMap<String, String>,
}

impl PreparedTask {
    fn fingerprint(&self) -> Result<String> {
        let mut payload = serde_json::to_value(&self.payload)?;
        payload["created_at"] = Value::Null;
        Ok(digest(&serde_json::to_vec(
            &json!({"payload":payload,"prompt":self.prompt}),
        )?))
    }
}

fn task_id(operation: Uuid) -> Uuid {
    crate::journal::derived_uuid(&[b"research-task", operation.as_bytes()])
}

impl ResearchTask {
    pub(crate) fn permits_root(&self, id: Uuid) -> bool {
        self.payload.target.id == id || self.payload.scope.update_rules.contains_key(&id)
    }

    pub(crate) fn permits_template(&self, id: Uuid, version: u32) -> bool {
        self.payload
            .scope
            .template_choices
            .values()
            .any(|choice| choice.id == id && choice.version == version)
    }

    pub(crate) fn content_template_choice(&self, role: &str) -> Option<(Uuid, u32)> {
        self.payload
            .scope
            .template_choices
            .get(role)
            .map(|choice| (choice.id, choice.version))
    }

    pub(crate) fn permits_new_direction_sections(&self) -> bool {
        self.payload
            .scope
            .create_rules
            .iter()
            .any(|rule| rule.kind == Kind::Section && rule.owner_scope.contains("new_direction"))
    }

    pub(crate) fn permits_reference_attachments(&self) -> bool {
        self.payload
            .scope
            .create_rules
            .iter()
            .any(|rule| rule.kind == Kind::Attachment && rule.owner_scope.contains("new_reference"))
    }
}

impl Workspace {
    pub fn register_task(&self, operation: Uuid, options: TaskOptions) -> Result<ResearchTask> {
        self.register_reviewed_task(operation, options, None)
    }

    pub(crate) fn preview_task(&self, operation: Uuid, options: TaskOptions) -> Result<Value> {
        self.read(|db, _| {
            let prepared = self.prepare_task(db, task_id(operation), &options)?;
            Ok(
                json!({"operation_id":operation,"plan":prepared.fingerprint()?,
                "payload":prepared.payload,"prompt":prepared.prompt}),
            )
        })
    }

    pub(crate) fn register_reviewed_task(
        &self,
        operation: Uuid,
        options: TaskOptions,
        plan: Option<&str>,
    ) -> Result<ResearchTask> {
        let id = task_id(operation);
        let mut request = json!({"create_task": options});
        if let Some(plan) = plan {
            request["plan"] = json!(plan);
        }
        self.write_transaction(operation, &request, |db, _files| {
            let prepared = self.prepare_task(db, id, &options)?;
            if let Some(plan) = plan {
                if prepared.fingerprint()? != plan {
                    return Err(Error::new("PLAN_STALE", "任务上下文或授权依据已变化，请重新预览"));
                }
            }
            let PreparedTask {payload, prompt, context} = prepared;
            let raw = serde_json::to_string(&payload)?;
            db.execute(
                "INSERT INTO research_tasks (task_id, workspace_id, payload, payload_hash, prompt, context, status, created_at, output_status)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'open', ?7, 'registered')",
                params![id.to_string(), payload.workspace_id.to_string(), raw, digest(raw.as_bytes()), prompt,
                    serde_json::to_string(&context)?, payload.created_at],
            )?;
            Ok((true, json!({"task_id": id})))
        })?;
        self.research_task(id)
    }

    fn prepare_task(
        &self,
        db: &Connection,
        task_id: Uuid,
        options: &TaskOptions,
    ) -> Result<PreparedTask> {
        let workspace: String = db.query_row(
            "SELECT workspace_id FROM workspace_meta WHERE singleton=1",
            [],
            |row| row.get(0),
        )?;
        let workspace_id = uuid(&workspace)?;
        let record = require_record(db, options.target_id)?;
        ensure_active(&record)?;
        if options.include_reference_attachments && !options.include_references {
            return Err(Error::new(
                "INVALID_TARGET",
                "允许文献附件前，请先授权补充文献",
            ));
        }
        if !matches!(record.role(), "branch" | "direction" | "topic") {
            return Err(Error::new(
                "INVALID_TARGET",
                "请选择普通分类、方向或具体选题作为调研对象",
            ));
        }
        if !options.update_target_fields.is_empty()
            && (!matches!(record.role(), "direction" | "topic")
                || !options
                    .update_target_fields
                    .iter()
                    .all(|field| TARGET_RESEARCH_FIELDS.contains(&field.as_str())))
        {
            return Err(Error::new(
                "INVALID_INPUT",
                "仅支持授权更新当前方向或具体选题的英文名称、简介、关键词和调研截止日期",
            ));
        }
        if (options.create_topics && !matches!(record.role(), "direction" | "branch"))
            || (options.create_topics && record.role() == "branch" && !options.create_directions)
            || (options.create_directions && record.role() != "branch")
        {
            return Err(Error::new(
                "INVALID_TARGET",
                "挂载位置与任务要新增的对象类型不匹配",
            ));
        }
        let timestamp = now();
        let target = Target {
            id: record.id,
            kind: record.kind,
            role: record.role().into(),
            title: record.title().to_owned(),
        };
        let mut scope = options.scope();
        let mut context = BTreeMap::new();
        let mut baseline = BTreeMap::from([(record.id, baseline_record(&record))]);
        let mut templates = Vec::new();
        for role in ["branch", "direction", "topic", "reference"] {
            let template =
                if role == "direction" && options.create_directions && !options.topic_markdown {
                    directory_definition()
                } else {
                    default_template(db, role, "content")?
                };
            scope.template_choices.insert(
                role.into(),
                TemplateBinding {
                    id: template.id,
                    version: template.version,
                },
            );
            templates.push(template);
        }
        let score_roles = [
            (
                "direction",
                target.role == "direction" || options.create_directions,
            ),
            ("topic", target.role == "topic" || options.create_topics),
        ];
        let allowed_scores: BTreeSet<_> = score_roles
            .into_iter()
            .filter_map(|(role, reachable)| {
                (options.include_evaluations && reachable).then_some(role)
            })
            .collect();
        if options
            .score_templates
            .keys()
            .any(|role| !allowed_scores.contains(role.as_str()))
        {
            return Err(Error::new(
                "INVALID_INPUT",
                "只能为本次授权评估的对象类型选择评分模板",
            ));
        }
        for role in allowed_scores {
            let score = if let Some(binding) = options.score_templates.get(role) {
                let template = template_by_version(db, binding.id, binding.version)?
                    .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "找不到指定的评分模板版本"))?;
                if template.kind != "score"
                    || !template.applicable_to.iter().any(|item| item == role)
                {
                    return Err(Error::new(
                        "INVALID_TEMPLATE",
                        "评分模板不适用于所选对象类型",
                    ));
                }
                template
            } else {
                default_template(db, role, "score")?
            };
            scope.template_choices.insert(
                format!("score/{role}"),
                TemplateBinding {
                    id: score.id,
                    version: score.version,
                },
            );
            if !templates
                .iter()
                .any(|template| template.id == score.id && template.version == score.version)
            {
                templates.push(score);
            }
        }
        let target_template = bound_template(db, &record)?;
        if !templates.iter().any(|template| {
            template.id == target_template.id && template.version == target_template.version
        }) {
            templates.push(target_template.clone());
        }
        let mut materials = Vec::new();
        for id in &options.read_only_refs {
            let candidate = require_record(db, *id)?;
            ensure_active(&candidate)?;
            if !matches!(candidate.kind, Kind::Reference | Kind::Resource) {
                return Err(Error::new(
                    "INVALID_TARGET",
                    "只读材料必须为工作区中的文献或科研资源",
                ));
            }
            baseline.insert(candidate.id, baseline_record(&candidate));
            let fields: BTreeMap<_, _> = [
                "title",
                "type",
                "authors",
                "year",
                "venue",
                "publisher",
                "doi",
                "identifiers",
                "url",
                "organization",
                "version",
                "license",
                "verification_status",
            ]
            .into_iter()
            .filter_map(|key| candidate.fields.get(key).map(|value| (key, value)))
            .collect();
            materials.push(json!({"id": candidate.id, "kind": candidate.kind, "revision": candidate.revision, "fields": fields}));
        }
        let mut sections = Vec::new();
        for id in options.update_sections.union(&options.context_sections) {
            let section = require_record(db, *id)?;
            ensure_active(&section)?;
            if section.kind != Kind::Section
                || section.scope_id != Some(record.id)
                || section.fields.get("personal") == Some(&Value::Bool(true))
            {
                return Err(Error::new(
                    "INVALID_TARGET",
                    "任务只接收当前目标直属的非个人板块",
                ));
            }
            let markdown = describe_markdown(self, section.clone())?;
            if !matches!(markdown.state, "available" | "unregistered") {
                return Err(
                    Error::new("BODY_CONFLICT", "生成任务前请同步或修复所选正文")
                        .with_details(json!({"id": section.id, "state": markdown.state})),
                );
            }
            baseline.insert(section.id, baseline_record(&section));
            let body_file = options.context_sections.contains(id).then(|| {
                let path = format!("context/contents/{id}.md");
                context.insert(path.clone(), markdown.body.unwrap_or_default());
                path
            });
            sections.push(json!({
                "id": section.id,
                "key": section.fields.get("key"),
                "title": section.title(),
                "revision": section.revision,
                "allow_update": options.update_sections.contains(id),
                "body_file": body_file,
            }));
        }
        let target_fields: BTreeMap<_, _> = TARGET_RESEARCH_FIELDS
            .iter()
            .copied()
            .filter_map(|key| record.fields.get(key).map(|value| (key, value)))
            .collect();
        let child_categories: Vec<Value> = active_children(db, Kind::Category, record.id)?
            .iter()
            .map(|child| {
                json!({"id": child.id, "title": child.title(), "revision": child.revision,
                    "role": child.role(), "archived": child.archived_at.is_some()})
            })
            .collect();
        let topics: Vec<Value> = active_children(db, Kind::Topic, record.id)?
            .iter()
            .map(|topic| {
                json!({"id": topic.id, "title": topic.title(), "revision": topic.revision,
                    "archived": topic.archived_at.is_some()})
            })
            .collect();
        let mut ancestry =
            vec![json!({"id":record.id,"role":record.role(),"title":record.title()})];
        let mut ancestors = BTreeSet::from([record.id]);
        let mut parent = record.scope_id;
        while let Some(id) = parent {
            if !ancestors.insert(id) {
                return Err(Error::new(
                    "WORKSPACE_CORRUPT",
                    "调研目标的分类路径存在循环",
                ));
            }
            let ancestor = require_record(db, id)?;
            ancestry
                .push(json!({"id":ancestor.id,"role":ancestor.role(),"title":ancestor.title()}));
            parent = ancestor.scope_id;
        }
        ancestry.reverse();
        context.insert(
            "context/category_tree.json".into(),
            serde_json::to_string_pretty(&ancestry)?,
        );
        context.insert("context/existing_records.json".into(),
            serde_json::to_string_pretty(&json!({"target": target, "target_fields": target_fields,
                "child_categories": child_categories, "topics": topics, "sections": sections, "baseline": baseline,
                "read_only_materials": materials, "content_template": {"id": target_template.id,"version":target_template.version},
                "current_evaluation_id": record.identifier("current_evaluation_id")?}))?);
        context.insert(
            "templates/versions.json".into(),
            serde_json::to_string_pretty(&templates)?,
        );
        for (name, body) in crate::specifications::task_specifications(target.kind) {
            context.insert(format!("specifications/{name}"), body.into());
        }
        if options.include_constraints {
            let constraints: Option<String> = db
                .query_row(
                    "SELECT value FROM workspace_settings WHERE key='research_constraints'",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(constraints) = constraints {
                context.insert("context/research_constraints.json".into(), constraints);
            }
        }
        context.insert(
            "specifications/交换包规范.md".into(),
            include_str!("../../../docs/v0.1.4/08_导入导出与数据包规范.md").into(),
        );
        context.insert(
            "specifications/调研任务与外部接口.md".into(),
            crate::specifications::task_interface_specification(),
        );
        let payload = TaskPayload {
            task_format_version: 1,
            task_id,
            workspace_id,
            target,
            scope,
            baseline,
            created_at: timestamp,
            context_files: context
                .iter()
                .map(|(path, body)| ContextEntry {
                    path: path.clone(),
                    size_bytes: body.len(),
                    sha256: digest(body.as_bytes()),
                })
                .collect(),
            task_type: options.task_type.clone(),
        };
        let prompt = render_prompt(&payload, &templates);
        Ok(PreparedTask {
            payload,
            prompt,
            context,
        })
    }

    pub fn research_task(&self, task_id: Uuid) -> Result<ResearchTask> {
        self.read(|db, _| read_task(db, task_id))
    }

    pub fn research_tasks(&self) -> Result<Vec<ResearchTask>> {
        self.read(|db, _| {
            let mut statement =
                db.prepare("SELECT task_id FROM research_tasks ORDER BY created_at DESC, task_id")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.map(|id| read_task(db, uuid(&id?)?)).collect()
        })
    }

    pub(crate) fn task_history(&self, query: TaskHistoryQuery) -> Result<TaskHistoryPage> {
        if query
            .status
            .as_deref()
            .is_some_and(|status| !matches!(status, "open" | "closed" | "cancelled"))
        {
            return Err(Error::new("INVALID_INPUT", "请选择有效的调研任务状态"));
        }
        let search = crate::records::normalize(query.query.as_deref().unwrap_or_default());
        let limit = query.limit.unwrap_or(25).clamp(1, 200) as usize;
        self.read(|db, _| {
            let cursor = query.cursor.map(|id| id.to_string());
            let cutoff: Option<String> = cursor.as_ref().map(|id| {
                db.query_row("SELECT created_at FROM research_tasks WHERE task_id=?1", [id], |row| row.get(0))
                    .optional()?
                    .ok_or_else(|| Error::new("INVALID_INPUT", "调研任务分页位置已失效"))
            }).transpose()?;
            let mut select = db.prepare_cached(
                "SELECT task_id, json_extract(payload,'$.target.title'), json_extract(payload,'$.task_type'),
                        created_at, status, (SELECT count(*) FROM research_task_returns r WHERE r.task_id=t.task_id)
                 FROM research_tasks t
                 WHERE (?1 IS NULL OR status=?1)
                   AND (?2 IS NULL OR created_at < ?2 OR (created_at = ?2 AND task_id > ?3))
                 ORDER BY created_at DESC, task_id LIMIT ?4",
            )?;
            let row_limit = if search.is_empty() { limit as i64 + 1 } else { -1 };
            let mut rows = select.query(params![query.status, cutoff, cursor, row_limit])?;
            let mut items = Vec::with_capacity(limit);
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let title: String = row.get(1)?;
                let kind: String = row.get(2)?;
                if !search.is_empty() && ![&id, &title, &kind].iter().any(|text| {
                    crate::records::normalize(text).contains(&search)
                }) {
                    continue;
                }
                if items.len() == limit {
                    let next_cursor = items.last().map(|item: &TaskHistoryRow| item.task_id);
                    return Ok(TaskHistoryPage {items, next_cursor});
                }
                items.push(TaskHistoryRow {
                    task_id: uuid(&id)?,
                    target_title: title,
                    task_type: kind,
                    created_at: row.get(3)?,
                    status: row.get(4)?,
                    return_count: row.get(5)?,
                });
            }
            Ok(TaskHistoryPage {items, next_cursor: None})
        })
    }

    pub fn close_task(&self, task_id: Uuid, cancelled: bool) -> Result<ResearchTask> {
        let desired = if cancelled { "cancelled" } else { "closed" };
        self.write_transaction(
            Uuid::new_v4(),
            &json!({"task": task_id, "status": desired}),
            |db, _| {
                let task = read_task(db, task_id)?;
                if task.status == desired {
                    return Ok((false, Value::Null));
                }
                if task.status != "open" {
                    return Err(Error::new("TASK_CLOSED", "该任务已经关闭或取消"));
                }
                db.execute(
                    "UPDATE research_tasks SET status = ?2 WHERE task_id = ?1",
                    params![task_id.to_string(), desired],
                )?;
                Ok((true, Value::Null))
            },
        )?;
        self.research_task(task_id)
    }

    pub fn export_task(&self, task_id: Uuid, output: &Path) -> Result<ResearchTask> {
        let (task, context) =
            self.read(|db, _| Ok((read_task(db, task_id)?, read_task_context(db, task_id)?)))?;
        let output = outside_workspace(self, output)?;
        let written = write_task_archive(&task, &context, &output);
        let status = if written.is_ok() {
            "exported"
        } else {
            "failed"
        };
        self.write_transaction(
            Uuid::new_v4(),
            &json!({"task_output": task_id, "status": status, "path": output}),
            |db, _| {
                db.execute(
                    "UPDATE research_tasks SET output_status=?2, output_path=?3 WHERE task_id=?1",
                    params![task_id.to_string(), status, output.to_string_lossy()],
                )?;
                Ok((false, Value::Null))
            },
        )?;
        if let Err(error) = written {
            return Err(Error::new(
                error.code,
                format!("任务已登记，导出失败。{}", error.message),
            )
            .with_details(json!({"task_id": task_id})));
        }
        self.research_task(task_id)
    }
}

impl TaskOptions {
    fn scope(&self) -> TaskScope {
        let research = [
            "title",
            "title_en",
            "summary",
            "aliases",
            "tags",
            "keywords",
            "search_terms",
            "research_status",
            "attention",
            "research_as_of",
            "sort_order",
            "source_note",
        ];
        let mut rules = Vec::new();
        if self.create_directions {
            rules.push(rule(Kind::Category, &["target"], &research, &[]));
        }
        if self.create_topics {
            rules.push(rule(
                Kind::Topic,
                &["target", "new_direction"],
                &research,
                &[],
            ));
        }
        if self.topic_markdown {
            rules.push(rule(
                Kind::Section,
                &["new_topic", "new_direction"],
                &[
                    "title",
                    "key",
                    "body",
                    "content_status",
                    "sort_order",
                    "research_as_of",
                    "source_note",
                ],
                &[],
            ));
        }
        if self.include_references {
            rules.push(rule(
                Kind::Reference,
                &["linked"],
                &[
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
                    "source_note",
                ],
                &[],
            ));
            rules.push(rule(
                Kind::ReferenceEvidence,
                &["authorized_link"],
                &["purpose", "locator", "note", "sort_order", "source_note"],
                &[],
            ));
            if self.include_reference_attachments {
                rules.push(rule(
                    Kind::Attachment,
                    &["new_reference"],
                    &[
                        "display_name",
                        "original_name",
                        "sha256",
                        "size_bytes",
                        "asset_file",
                        "omitted",
                        "extension",
                        "mime_type",
                        "description",
                        "source_note",
                        "tags",
                    ],
                    &[],
                ));
            }
        }
        if self.include_resources {
            rules.push(rule(
                Kind::Resource,
                &["linked"],
                &[
                    "title",
                    "type",
                    "url",
                    "version",
                    "release_date",
                    "organization",
                    "license",
                    "summary",
                    "body",
                    "keywords",
                    "tags",
                    "source_note",
                ],
                &[],
            ));
        }
        if self.include_references || self.include_resources {
            let types: Vec<_> = [
                self.include_references.then_some("reference_link"),
                self.include_resources.then_some("resource_link"),
                self.include_reference_attachments
                    .then_some("attachment_link"),
            ]
            .into_iter()
            .flatten()
            .collect();
            let mut owners = vec!["target", "new_topic", "new_direction", "authorized_section"];
            let mut fields = vec!["note", "sort_order", "source_note"];
            if self.include_reference_attachments {
                owners.push("new_reference");
                fields.extend(["display_name_override", "purpose"]);
            }
            rules.push(rule(Kind::Relation, &owners, &fields, &types));
        }
        if self.include_evaluations {
            rules.push(rule(
                Kind::Evaluation,
                &["target", "new_topic", "new_direction"],
                &[
                    "template_snapshot",
                    "scores",
                    "conclusion",
                    "evaluator",
                    "research_as_of",
                    "evaluated_at",
                    "source_note",
                    "suggest_current",
                ],
                &[],
            ));
        }
        let mut updates: BTreeMap<_, _> = self
            .update_sections
            .iter()
            .map(|id| {
                (
                    *id,
                    UpdateRule {
                        fields: strings(&["content_status", "research_as_of", "source_note"]),
                        allow_body: true,
                    },
                )
            })
            .collect();
        if !self.update_target_fields.is_empty() {
            updates.insert(
                self.target_id,
                UpdateRule {
                    fields: self.update_target_fields.clone(),
                    allow_body: false,
                },
            );
        }
        TaskScope {
            create_rules: rules,
            update_rules: updates,
            read_only_refs: self.read_only_refs.clone(),
            template_choices: BTreeMap::new(),
            allow_reference_reuse: self.include_references,
            topic_limit: self.topic_limit,
        }
    }
}

fn strings(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).into()).collect()
}

fn rule(kind: Kind, owner: &[&str], fields: &[&str], relation: &[&str]) -> CreateRule {
    CreateRule {
        kind,
        owner_scope: strings(owner),
        fields: strings(fields),
        relation_types: strings(relation),
    }
}

fn baseline_record(record: &Record) -> Baseline {
    Baseline {
        kind: record.kind,
        revision: record.revision,
        body_hash: record.body_hash.clone(),
        owner_id: record.scope_id,
    }
}

fn render_prompt(payload: &TaskPayload, templates: &[Template]) -> String {
    let title = &payload.target.title;
    let focus = match payload.task_type.as_str() {
        "方向调研" | "完整方向调研" => "梳理研究现状、主要路线、前沿证据和未决问题。",
        "科研方向探索" => "按研究问题和技术路线梳理方向，说明各方向的边界与调研价值。",
        "具体选题挖掘" => {
            "结合已有选题避免重复，为每个候选写明研究问题、创新设想和可验证性。"
        }
        "方向前沿更新" => {
            "检查近期进展及其原始出处，逐项说明已授权板块中的新增、修正与仍待核实之处。"
        }
        "具体选题调研" | "研究方案与创新点分析" => {
            "分析研究问题、相关工作的差异、实验条件、验证方案和主要风险。"
        }
        "补充文献" | "领域文献调研" => {
            "按研究问题补充可核验的文献，对每条引用标明用途、出处和具体证据位置。"
        }
        "重新评估" => "按登记的评分模板逐维检查证据，为有依据的维度给出候选评分和理由。",
        _ => "按所选任务和授权范围开展调研，列出证据和仍待核实的问题。",
    };
    let scope = serde_json::to_string_pretty(&payload.scope).unwrap_or_default();
    let scoring: Vec<Value> = templates
        .iter()
        .filter(|template| template.kind == "score")
        .map(score_snapshot)
        .collect();
    let score_rules = if scoring.is_empty() {
        String::new()
    } else {
        format!(
            "\n## 评分模板快照\n\n按对象类型查 scope.template_choices 的 score/direction 或 score/topic，复制对应的评分快照和维度。\n\n{}\n",
            serde_json::to_string_pretty(&scoring).unwrap_or_default()
        )
    };
    let attachment_rules = if payload
        .scope
        .create_rules
        .iter()
        .any(|rule| rule.kind == Kind::Attachment)
    {
        "携带实际文件时返回 ZIP，根目录放 package.json。附件关联本次新建的文献，填写题名及可核对的标识或出处。已有文献及其附件只读。"
    } else {
        "本任务未授权导入文献附件；如需携带文件，请重新生成任务并授权。"
    };
    let topic_guide = if payload.target.kind == Kind::Topic {
        format!(
            "- 参阅 specifications/{} 的「回写一个已有选题」，按本任务实际授权填写结果。\n",
            crate::specifications::TOPIC_RESEARCH_GUIDE,
        )
    } else {
        String::new()
    };
    format!(
        "# {task_type}\n\n研究对象为「{title}」。{focus}请阅读随附的上下文、授权和交换包规范。\n\n\
        - 区分有出处的事实、分析判断和待验证推测。文献列出实际来源和定位。缺少证据时留空。\n\
        - 使用 ResearchAtlas 交换包 1.0。将 {task_id} 填入 manifest.source.task_id，将 {workspace_id} 填入 manifest.source_workspace_id。仅新增文献或关联时也须填写。\n\
        - 无实际附件时返回一个 UTF-8 JSON，顶层为 manifest 和 records，Markdown 放在记录的 body 字段。\n\
        - 输出范围以工作区保存的任务约束为准。按明确的稳定 ID 引用已有对象。\n\
        - 新增方向、选题或文献时可省略 content_template，应用使用原任务登记的模板版本。\n\
        - 查看 context/existing_records.json 的 target_fields 了解目标的简介和关键词，并核对 child_categories 与 topics，避免重复提出已有方向或选题。\n\
        - 查看 context/existing_records.json 的 sections，将板块 ID 对应到名称和键；只有 allow_update 为 true 且 task.json 中授权的板块可以回写。body_file 为 null 表示未附正文。\n\
        - 回写已有对象时，只提交 scope.update_rules 中列出的字段，用 baseline 的 revision 填写 expect_revision。修改板块正文时还须原样复制 body_hash 至 expect_body_hash。\n\
        - {attachment_rules}\n\
        {topic_guide}- 评分是候选判断。个人兴趣由用户填写。\n\n## 授权范围\n\n{scope}\n{score_rules}",
        task_type = payload.task_type,
        task_id = payload.task_id,
        workspace_id = payload.workspace_id,
    )
}

fn write_task_archive(
    task: &ResearchTask,
    context: &BTreeMap<String, String>,
    output: &Path,
) -> Result<()> {
    verify_context(&task.payload, context)?;
    let parent = output
        .parent()
        .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "无法找到任务包输出目录"))?;
    let stage = tempfile::Builder::new()
        .prefix(".researchatlas-task-")
        .tempdir_in(parent)?;
    let temporary = stage.path().join("output.zip");
    let mut archive = ZipWriter::new(File::create(&temporary)?);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let add = |archive: &mut ZipWriter<File>, path: &str, body: &[u8]| -> Result<()> {
        archive
            .start_file(path, options)
            .map_err(|error| Error::new("ZIP_WRITE_FAILED", error.to_string()))?;
        archive.write_all(body)?;
        Ok(())
    };
    add(
        &mut archive,
        "task.json",
        &serde_json::to_vec_pretty(&task.payload)?,
    )?;
    add(&mut archive, "prompt.md", task.prompt.as_bytes())?;
    for expected in &task.payload.context_files {
        add(
            &mut archive,
            &expected.path,
            context[&expected.path].as_bytes(),
        )?;
    }
    let file = archive
        .finish()
        .map_err(|error| Error::new("ZIP_WRITE_FAILED", error.to_string()))?;
    file.sync_all()?;
    drop(file);
    durable_rename(&temporary, output, false)
}

fn verify_context(payload: &TaskPayload, context: &BTreeMap<String, String>) -> Result<()> {
    for expected in &payload.context_files {
        let body = context
            .get(&expected.path)
            .ok_or_else(|| Error::new("TASK_CONTEXT_MISSING", "本地任务缺少原始上下文"))?;
        if body.len() != expected.size_bytes || digest(body.as_bytes()) != expected.sha256 {
            return Err(Error::new(
                "TASK_CONTEXT_MISMATCH",
                "本地任务上下文与原始载荷不一致",
            ));
        }
    }
    Ok(())
}

fn read_task_context(db: &Connection, task_id: Uuid) -> Result<BTreeMap<String, String>> {
    let context: String = db.query_row(
        "SELECT context FROM research_tasks WHERE task_id=?1",
        [task_id.to_string()],
        |row| row.get(0),
    )?;
    Ok(serde_json::from_str(&context)?)
}

pub(crate) fn inspect_task(db: &Connection, id: Uuid, workspace_id: Uuid) -> Result<()> {
    let task = read_task(db, id)?;
    if task.payload.workspace_id != workspace_id {
        return Err(Error::new("TASK_MISMATCH", "调研任务属于另一工作区"));
    }
    verify_context(&task.payload, &read_task_context(db, id)?)
}

fn read_task(db: &Connection, task: Uuid) -> Result<ResearchTask> {
    let result: Option<(String, String, String, String, String, Option<String>)> = db.query_row(
        "SELECT payload, payload_hash, prompt, status, output_status, output_path FROM research_tasks WHERE task_id=?1",
        [task.to_string()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
    ).optional()?;
    let (raw, payload_hash, prompt, status, output_status, output_path) =
        result.ok_or_else(|| {
            Error::new("TASK_NOT_FOUND", "当前工作区没有此调研任务")
                .with_details(json!({"task_id": task}))
        })?;
    let payload: TaskPayload = serde_json::from_str(&raw)?;
    if payload.task_format_version != 1
        || payload.task_id != task
        || digest(raw.as_bytes()) != payload_hash
    {
        return Err(Error::new(
            "TASK_MISMATCH",
            "本地调研任务载荷身份或散列不符",
        ));
    }
    let mut query = db.prepare_cached("SELECT operation_id FROM research_task_returns WHERE task_id=?1 ORDER BY applied_at, operation_id")?;
    let rows = query.query_map([task.to_string()], |row| row.get::<_, String>(0))?;
    let returns = rows.map(|id| uuid(&id?)).collect::<Result<Vec<_>>>()?;
    Ok(ResearchTask {
        payload,
        payload_hash,
        prompt,
        status,
        output_status,
        output_path,
        returns,
    })
}

fn uuid(value: &str) -> Result<Uuid> {
    Uuid::parse_str(value)
        .map_err(|_| Error::new("WORKSPACE_CORRUPT", "工作区记录包含无法解析的 ID"))
}

pub(crate) fn authenticate_task(
    db: &Connection,
    task_id: Uuid,
    workspace_id: Uuid,
) -> Result<ResearchTask> {
    let task = read_task(db, task_id)?;
    if task.payload.workspace_id != workspace_id {
        return Err(Error::new("TASK_MISMATCH", "本地任务与来源工作区不符"));
    }
    if task.status != "open" {
        return Err(Error::new("TASK_CLOSED", "原调研任务已关闭或取消"));
    }
    let target = require_record(db, task.payload.target.id)
        .map_err(|_| Error::new("TASK_MISMATCH", "原任务目标已不可用"))?;
    if target.kind != task.payload.target.kind
        || target.role() != task.payload.target.role
        || target.deleted_at.is_some()
    {
        return Err(Error::new("TASK_MISMATCH", "原任务目标已删除或角色改变"));
    }
    Ok(task)
}

pub(crate) fn verify_task_copy(task: &ResearchTask, path: &Path) -> Result<()> {
    let file = File::open(path)?;
    if file.metadata()?.len() > 16 * 1024 * 1024 {
        return Err(Error::new("TASK_MISMATCH", "随结果返回的任务载荷过大"));
    }
    let copy: TaskPayload = serde_json::from_reader(file)
        .map_err(|_| Error::new("TASK_MISMATCH", "随结果返回的任务载荷无法解析"))?;
    if digest(&serde_json::to_vec(&copy)?) != task.payload_hash {
        return Err(Error::new(
            "TASK_MISMATCH",
            "返回包内的任务载荷与本地登记不一致",
        ));
    }
    Ok(())
}

pub(crate) fn validate_task_effects(
    editor: &Editor<'_>,
    task: &ResearchTask,
    input_effects: &[(Kind, Uuid, String, Fields)],
    matched_references: &BTreeSet<Uuid>,
    asset_changes: &[String],
) -> Result<()> {
    let effects = editor.effects()?;
    let newborn: HashMap<Uuid, &Record> = effects
        .iter()
        .filter(|(before, _)| before.is_none())
        .map(|(_, record)| (record.id, record))
        .collect();
    let scope = &task.payload.scope;
    let mut readable = scope.read_only_refs.clone();
    for hash in asset_changes {
        let belongs_to_new_attachment = newborn.values().any(|record| {
            record.kind == Kind::Attachment
                && record.fields.get("sha256").and_then(Value::as_str) == Some(hash)
        });
        let before: Option<String> = editor.db.query_row(
            "SELECT before_state FROM asset_history WHERE operation_id=?1 AND sha256=?2",
            params![editor.operation.to_string(), hash],
            |row| row.get(0),
        )?;
        if !task.permits_reference_attachments() || !belongs_to_new_attachment || before.is_some() {
            return Err(scope_error(
                task.payload.target.id,
                "任务只允许为新建文献带入新附件，不允许修改既有共享资产",
            )
            .with_details(json!({"id":task.payload.target.id,"aggregate":true})));
        }
    }
    if let Some(limit) = scope.topic_limit {
        let already: i64 = editor.db.query_row(
            "SELECT count(*) FROM change_entries ce JOIN research_task_returns tr ON tr.operation_id=ce.operation_id
             JOIN records r ON r.id=ce.record_id WHERE tr.task_id=?1 AND ce.before_json IS NULL AND r.kind='topic'",
            [task.payload.task_id.to_string()], |row| row.get(0),
        )?;
        let retired: Option<String> = editor
            .db
            .query_row(
                "SELECT value FROM workspace_settings WHERE key=?1",
                [format!("retired_task_topics:{}", task.payload.task_id)],
                |row| row.get(0),
            )
            .optional()?;
        let retired = retired
            .map(|value| serde_json::from_str::<i64>(&value))
            .transpose()
            .map_err(|_| Error::new("WORKSPACE_CORRUPT", "已清理任务选题的计数无效"))?
            .unwrap_or(0);
        if retired < 0 {
            return Err(Error::new("WORKSPACE_CORRUPT", "已清理任务选题的计数无效"));
        }
        let new_topics = newborn
            .values()
            .filter(|item| item.kind == Kind::Topic)
            .count() as i64;
        let total = already
            .checked_add(retired)
            .and_then(|value| value.checked_add(new_topics))
            .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "任务选题计数超出范围"))?;
        if total > i64::from(limit) {
            return Err(
                scope_error(task.payload.target.id, "新增选题数超出原任务上限")
                    .with_details(json!({"id":task.payload.target.id,"aggregate":true})),
            );
        }
    }
    for (kind, id, action, fields) in input_effects {
        if matches!(action.as_str(), "already_applied" | "already_modified") {
            continue;
        }
        let Some(rule) = scope.create_rules.iter().find(|rule| rule.kind == *kind) else {
            if scope.update_rules.contains_key(id) && matches!(action.as_str(), "update" | "merge")
            {
                continue;
            }
            return Err(scope_error(*id, "结果包含未授权的对象类型"));
        };
        if action == "reuse"
            && *kind == Kind::Reference
            && !scope.read_only_refs.contains(id)
            && !newborn.contains_key(id)
        {
            if !scope.allow_reference_reuse
                || (!matched_references.contains(id)
                    && matching_reference(editor.db, fields)?.is_none_or(|target| target.id != *id))
            {
                return Err(scope_error(*id, "既有文献未获只读复用授权"));
            }
            readable.insert(*id);
        }
        if *kind == Kind::Attachment {
            if !task.permits_reference_attachments()
                || fields.get("asset_file").and_then(Value::as_str).is_none()
            {
                return Err(scope_error(*id, "任务未授权文献附件，或附件缺少实际文件"));
            }
            if action == "reuse" {
                let local = require_record(editor.db, *id)?;
                if local.kind != Kind::Attachment
                    || local.fields.get("sha256") != fields.get("sha256")
                {
                    return Err(scope_error(*id, "复用附件与提供的文件不一致"));
                }
                readable.insert(*id);
            }
        }
        if action == "reuse" && *kind == Kind::Resource && !scope.read_only_refs.contains(id) {
            return Err(scope_error(*id, "既有资源未获只读复用授权"));
        }
        if action == "create" {
            if *kind == Kind::Relation
                && fields.get("relation_type") != Some(&json!("attachment_link"))
                && ["display_name_override", "purpose"]
                    .iter()
                    .any(|key| fields.contains_key(*key))
            {
                return Err(scope_error(*id, "文献附件字段不能用于其他关联"));
            }
            for field in fields.keys() {
                let allowed = if field == "body_file" {
                    rule.fields.contains("body")
                } else {
                    is_structural_field(field) || rule.fields.contains(field)
                };
                if !allowed {
                    return Err(scope_error(*id, format!("新增字段 {field} 未获授权")));
                }
            }
        }
        if action == "reuse"
            && matches!(
                kind,
                Kind::Topic | Kind::Category | Kind::Relation | Kind::ReferenceEvidence
            )
        {
            let local = require_record(editor.db, *id)?;
            if *kind == Kind::Relation
                && task.permits_reference_attachments()
                && local.fields.get("relation_type") == Some(&json!("attachment_link"))
                && local
                    .scope_id
                    .is_some_and(|owner| readable.contains(&owner))
                && local
                    .identifier("to_id")?
                    .is_some_and(|target| readable.contains(&target))
            {
                continue;
            }
            validate_created(editor.db, task, &local, &newborn, &readable)?;
        }
    }
    for (before, after) in &effects {
        if let Some(before) = before {
            let fields = changed_fields(before, after);
            let body_changed = before.body_hash != after.body_hash;
            if fields.is_empty()
                && !body_changed
                && before.archived_at == after.archived_at
                && before.deleted_at == after.deleted_at
            {
                continue;
            }
            let rule = scope
                .update_rules
                .get(&after.id)
                .ok_or_else(|| scope_error(after.id, "结果试图修改只读或未授权的已有记录"))?;
            let baseline = task
                .payload
                .baseline
                .get(&after.id)
                .ok_or_else(|| scope_error(after.id, "原任务未登记更新基线"))?;
            if baseline.revision != before.revision
                || baseline.body_hash != before.body_hash
                || baseline.kind != before.kind
                || baseline.owner_id != before.scope_id
            {
                return Err(Error::new("REVISION_CONFLICT", "已有记录与原任务基线不同，请生成新任务")
                    .with_details(json!({"id": after.id, "expected": baseline.revision, "actual": before.revision})));
            }
            if !fields.iter().all(|field| {
                rule.fields.contains(*field)
                    || (body_changed && matches!(*field, "verification_status"))
            }) || (body_changed && !rule.allow_body)
                || before.archived_at != after.archived_at
                || before.deleted_at != after.deleted_at
            {
                return Err(scope_error(
                    after.id,
                    "已有记录的最终字段、正文或生命周期变化超出任务授权",
                ));
            }
            continue;
        }
        validate_created(editor.db, task, after, &newborn, &readable)?;
    }
    Ok(())
}

fn changed_fields<'a>(before: &'a Record, after: &'a Record) -> BTreeSet<&'a str> {
    before
        .fields
        .keys()
        .chain(after.fields.keys())
        .filter(|field| before.fields.get(*field) != after.fields.get(*field))
        .map(String::as_str)
        .collect()
}

fn is_structural_field(field: &str) -> bool {
    matches!(
        field,
        "parent"
            | "role"
            | "direction"
            | "owner"
            | "owner_type"
            | "relation"
            | "relation_type"
            | "from"
            | "from_type"
            | "to"
            | "to_type"
            | "template"
            | "template_version"
            | "content_template"
            | "owner_role_at_evaluation"
            | "sections_complete"
            | "verification_status"
    )
}

fn validate_created(
    db: &Connection,
    task: &ResearchTask,
    record: &Record,
    newborn: &HashMap<Uuid, &Record>,
    readable: &BTreeSet<Uuid>,
) -> Result<()> {
    let scope = &task.payload.scope;
    if record.archived_at.is_some()
        || record.deleted_at.is_some()
        || record
            .fields
            .get("current_evaluation_id")
            .is_some_and(|value| !value.is_null())
    {
        return Err(scope_error(
            record.id,
            "调研结果不能变更归档状态或选择当前评估",
        ));
    }
    if matches!(record.kind, Kind::Category | Kind::Topic | Kind::Reference) {
        let allowed = scope
            .template_choices
            .get(record.role())
            .ok_or_else(|| scope_error(record.id, "没有授权的内容模板"))?;
        let template = bound_template(db, record)?;
        if template.id != allowed.id || template.version != allowed.version {
            return Err(scope_error(
                record.id,
                "新增对象绑定的内容模板超出原任务范围",
            ));
        }
    }
    let owner = record.scope_id;
    let owner_record = owner.and_then(|id| newborn.get(&id).copied());
    let owner_role = owner_record.map(|item| item.role());
    let target = Some(task.payload.target.id);
    let owner_scope = if owner == target {
        "target"
    } else if owner_role == Some("topic") {
        "new_topic"
    } else if owner_role == Some("direction") {
        "new_direction"
    } else if owner_role == Some("reference") {
        "new_reference"
    } else if owner_role == Some("section")
        || owner.is_some_and(|owner| scope.update_rules.contains_key(&owner))
    {
        "authorized_section"
    } else {
        ""
    };
    let rule = scope
        .create_rules
        .iter()
        .find(|rule| rule.kind == record.kind);
    match record.kind {
        Kind::Category => {
            if record.role() != "direction"
                || !rule.is_some_and(|rule| rule.owner_scope.contains(owner_scope))
            {
                return Err(scope_error(record.id, "方向没有挂在原授权分类下"));
            }
        }
        Kind::Topic | Kind::Evaluation => {
            if !rule.is_some_and(|rule| rule.owner_scope.contains(owner_scope)) {
                return Err(scope_error(
                    record.id,
                    "选题或评分的真实所有者超出原任务范围",
                ));
            }
            if record.kind == Kind::Evaluation {
                let role = record
                    .fields
                    .get("owner_role_at_evaluation")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let choice = scope
                    .template_choices
                    .get(&format!("score/{role}"))
                    .ok_or_else(|| scope_error(record.id, "任务未授权该评分模板类型"))?;
                let allowed = crate::templates::template_by_version(db, choice.id, choice.version)?
                    .ok_or_else(|| scope_error(record.id, "任务登记的评分模板版本不可用"))?;
                let snapshot = &record.fields["template_snapshot"];
                if snapshot.get("dimensions") != allowed.definition.get("dimensions")
                    || snapshot
                        .get("template_id")
                        .and_then(Value::as_str)
                        .and_then(|id| Uuid::parse_str(id).ok())
                        != Some(choice.id)
                    || snapshot.get("version").and_then(Value::as_u64)
                        != Some(u64::from(choice.version))
                    || record
                        .identifier("template_id")?
                        .is_some_and(|id| id != choice.id)
                    || record
                        .fields
                        .get("template_version")
                        .and_then(Value::as_u64)
                        .is_some_and(|version| version != u64::from(choice.version))
                {
                    return Err(scope_error(record.id, "候选评分使用了任务范围之外的模板"));
                }
                for reference in crate::evaluation::score_evidence_references(&record.fields)? {
                    if !newborn.contains_key(&reference) && !readable.contains(&reference) {
                        return Err(scope_error(record.id, "候选评分引用了任务未授权的已有文献")
                            .with_details(json!({"id": record.id, "reference_id": reference})));
                    }
                }
            }
        }
        Kind::Section => {
            let owner = owner_record
                .ok_or_else(|| scope_error(record.id, "新增板块只能属于任务新建的对象"))?;
            let template = bound_template(db, owner)?;
            let key = record.fields.get("key");
            let required = template.definition["sections"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item.get("key") == key));
            let empty = record
                .body_hash
                .as_deref()
                .is_none_or(|hash| hash == digest(b""));
            if !rule.is_some_and(|rule| rule.owner_scope.contains(owner_scope)) {
                if !required || !empty {
                    return Err(scope_error(record.id, "新增内容板块超出原任务范围"));
                }
            }
            if record.fields.get("personal") == Some(&Value::Bool(true)) && !empty {
                return Err(scope_error(record.id, "任务不能填充个人笔记"));
            }
        }
        Kind::Relation => {
            let relation_type = record
                .fields
                .get("relation_type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !rule.is_some_and(|rule| {
                rule.owner_scope.contains(owner_scope)
                    && rule.relation_types.contains(relation_type)
            }) || (relation_type == "attachment_link" && owner_scope != "new_reference")
                || (relation_type != "attachment_link" && owner_scope == "new_reference")
            {
                return Err(scope_error(record.id, "新增关联的所有者或类型未获授权"));
            }
            let target = record
                .identifier("to_id")?
                .ok_or_else(|| scope_error(record.id, "关联缺少对象"))?;
            if !newborn.contains_key(&target) && !readable.contains(&target) {
                return Err(scope_error(record.id, "新增关联指向未经授权的已有材料"));
            }
        }
        Kind::ReferenceEvidence => {
            let link_id = owner.ok_or_else(|| scope_error(record.id, "证据缺少文献关联"))?;
            let link = require_record(db, link_id)?;
            if rule.is_none()
                || link.kind != Kind::Relation
                || link.fields.get("relation_type") != Some(&json!("reference_link"))
            {
                return Err(scope_error(record.id, "文献证据必须属于已获授权的文献关联"));
            }
            validate_created(db, task, &link, newborn, readable)?;
        }
        Kind::Reference | Kind::Resource => {
            if rule.is_none()
                || !newborn.values().any(|item| {
                    item.kind == Kind::Relation
                        && item
                            .fields
                            .get("to_id")
                            .and_then(Value::as_str)
                            .is_some_and(|id| id == record.id.to_string())
                })
            {
                return Err(scope_error(record.id, "全局材料缺少本次调研所需的显式关联"));
            }
        }
        Kind::Attachment => {
            let attachment_id = record.id.to_string();
            let linked = newborn.values().any(|item| {
                item.kind == Kind::Relation
                    && item.fields.get("relation_type") == Some(&json!("attachment_link"))
                    && item.fields.get("to_id").and_then(Value::as_str)
                        == Some(attachment_id.as_str())
                    && item.scope_id.is_some_and(|owner| {
                        newborn
                            .get(&owner)
                            .is_some_and(|reference| reference.kind == Kind::Reference)
                    })
            });
            if !rule.is_some_and(|rule| rule.owner_scope.contains("new_reference")) || !linked {
                return Err(scope_error(record.id, "附件必须属于本次新建的授权文献"));
            }
        }
        _ => return Err(scope_error(record.id, "新增对象类型超出原任务范围")),
    }
    Ok(())
}

pub(crate) fn scope_error(id: Uuid, message: impl Into<String>) -> Error {
    Error::new("TASK_SCOPE_VIOLATION", message).with_details(json!({"id": id}))
}

pub(crate) fn note_return(
    db: &Connection,
    task: Uuid,
    operation: Uuid,
    package: Uuid,
) -> Result<()> {
    db.execute(
        "INSERT INTO research_task_returns (task_id, operation_id, package_id, applied_at) VALUES (?1, ?2, ?3, ?4)",
        params![task.to_string(), operation.to_string(), package.to_string(), now()],
    )?;
    Ok(())
}

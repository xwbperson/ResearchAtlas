use crate::{Error, Kind, RecordQuery, Result, Workspace};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn dispatch(workspace: &Workspace, command: &str, payload: Value) -> Result<Value> {
    dispatch_inner(workspace, command, payload, None)
}

pub fn dispatch_with_import_observer(
    workspace: &Workspace,
    command: &str,
    payload: Value,
    observer: &crate::ImportObserver<'_>,
) -> Result<Value> {
    dispatch_inner(workspace, command, payload, Some(observer))
}

pub fn preview_export_from_payload(
    workspace: &Workspace,
    payload: Value,
    observer: Option<&crate::ExportObserver<'_>>,
) -> Result<Value> {
    if !payload.is_object() {
        return Err(Error::new("INVALID_INPUT", "请求参数必须为 JSON 对象"));
    }
    let scope = payload
        .get("scope")
        .cloned()
        .map(decode)
        .transpose()?
        .unwrap_or_default();
    let limits = payload
        .get("limits")
        .cloned()
        .map(decode)
        .transpose()?
        .unwrap_or_default();
    let format = payload
        .get("format")
        .cloned()
        .map(decode)
        .transpose()?
        .unwrap_or_default();
    workspace.preview_export_observed(format, scope, limits, observer)
}

fn dispatch_inner(
    workspace: &Workspace,
    command: &str,
    payload: Value,
    observer: Option<&crate::ImportObserver<'_>>,
) -> Result<Value> {
    if !payload.is_object() {
        return Err(Error::new("INVALID_INPUT", "请求参数必须为 JSON 对象"));
    }
    let (group, action) = command
        .split_once(' ')
        .ok_or_else(|| unsupported(command))?;
    match (group, action) {
        ("workspace", "info") => Ok(json!(workspace.info()?)),
        ("workspace", "home-activity") => Ok(json!(workspace.home_activity(decode(payload)?)?)),
        ("workspace", "research-overview") => workspace.research_overview(
            id(&payload, "id")?,
            payload.get("include_archived") == Some(&Value::Bool(true)),
        ),
        ("workspace", "doctor") => Ok(json!(workspace.doctor()?)),
        ("workspace", "verify-recovery") => Ok(json!(workspace.verify_recovery()?)),
        ("workspace", "specifications-status") => workspace.specifications_status(),
        ("workspace", "refresh-specifications") => {
            let operation = optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
            workspace.refresh_specifications(operation)
        }
        ("workspace", "repair-schema") => workspace.repair_schema(payload["confirmed"] == true),
        ("workspace", "constraints") => Ok(json!(workspace.research_constraints()?)),
        ("workspace", "save-constraints") => {
            let operation = optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
            let settings = payload
                .get("settings")
                .cloned()
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供科研约束设置"))?;
            workspace.save_research_constraints(operation, decode(settings)?)
        }
        ("workspace", "sync-markdown") => {
            Ok(json!({"registered":workspace.synchronize_markdown()?}))
        }
        ("workspace", "backup") => {
            let path = payload
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供完整备份输出的位置"))?;
            workspace.backup(std::path::Path::new(path))
        }
        ("workspace", "repair-preview") => Ok(json!(workspace.preview_repair(decode(payload)?)?)),
        ("workspace", "repair-apply") => {
            let plan = payload
                .get("plan")
                .cloned()
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供修复预览和现场副本"))?;
            workspace.apply_repair(
                decode(plan)?,
                payload.get("confirmed") == Some(&Value::Bool(true)),
            )
        }
        ("workspace", "rebuild-index") => workspace.rebuild_index(),
        ("category", "tree") => Ok(json!(workspace.tree(decode(payload)?)?)),
        ("category", "tree-snapshot") => Ok(json!(workspace.tree_snapshot(decode(payload)?)?)),
        ("topic", "similar") => workspace.similar_topics(decode(payload)?),
        ("relation", "graph") => workspace.research_graph(decode(payload)?),
        ("relation", "materials") => Ok(json!(workspace.material_links(decode(payload)?)?)),
        ("category", "convert") => run_single(
            workspace,
            &payload,
            json!({
                "action":"convert","id":id(&payload,"id")?,"expect_revision":payload.get("expect_revision"),
                "role":payload.get("role"),"migrate_to":payload.get("migrate_to"),
                "new_direction_title":payload.get("new_direction_title"),"template_id":payload.get("template_id"),
                "template_version":payload.get("template_version"),"unlink":payload.get("unlink").cloned().unwrap_or_else(||json!([])),
                "confirmed":payload.get("confirmed").and_then(Value::as_bool).unwrap_or(false),
            }),
        ),
        ("record", "path") => Ok(json!(workspace.path_titles(id(&payload, "id")?)?)),
        ("record", "location") => {
            let id = id(&payload, "id")?;
            workspace.read(|db, _| {
                Ok(json!(crate::queries::RecordLocation::new(
                    db,
                    crate::records::require_record(db, id)?
                )?))
            })
        }
        ("record", "list") => Ok(json!(workspace.list_records(decode(payload)?)?)),
        ("record", "get") => Ok(json!(workspace.record(id(&payload, "id")?)?)),
        ("section" | "resource" | "prompt", "get") => get_markdown(workspace, group, &payload),
        ("section" | "resource", "review-disk-body") => workspace.review_unregistered_body(
            id(&payload, "id")?,
            group_kind(group).expect("Markdown record type"),
        ),
        ("section" | "resource", "adopt-disk-body") => workspace.adopt_unregistered_body(
            optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4),
            id(&payload, "id")?,
            group_kind(group).expect("Markdown record type"),
            payload["expect_revision"]
                .as_i64()
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供已核对的对象修订"))?,
            payload["sha256"]
                .as_str()
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供已核对的正文 SHA-256"))?,
        ),
        ("section", "progress") => workspace.content_progress(id(&payload, "id")?),
        ("section", "export") => {
            let id = id(&payload, "id")?;
            let path = payload
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供输出 Markdown 文件路径"))?;
            workspace.export_data(decode(json!({"path":path,"format":"markdown","scope":{
                "roots":[id],"personal":payload.get("personal").and_then(Value::as_bool).unwrap_or(false),
            }}))?)
        }
        ("section", "draft-load") => Ok(json!(workspace.draft(id(&payload, "id")?)?)),
        ("section", "draft-save") => {
            let mut fields = payload;
            let expected = fields
                .as_object_mut()
                .expect("checked payload")
                .remove("expected_draft")
                .map(decode::<Option<crate::Draft>>)
                .transpose()?;
            let draft = decode(fields)?;
            let saved = match expected {
                Some(expected) => workspace.save_draft_if_matches(draft, expected.as_ref())?,
                None => workspace.save_draft(draft)?,
            };
            Ok(json!(saved))
        }
        ("section", "draft-clear") => {
            let id = id(&payload, "id")?;
            if let Some(expected) = payload.get("expected_draft") {
                let expected: crate::Draft = decode(expected.clone())?;
                if expected.id != id {
                    return Err(Error::new("INVALID_INPUT", "草稿身份与对象不符"));
                }
                return Ok(json!(workspace.clear_draft_if_matches(&expected)?));
            }
            let body = payload
                .get("body")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供已保存或明确放弃的草稿正文"))?;
            Ok(json!(workspace.clear_draft(id, body)?))
        }
        ("search", "query") => Ok(json!(workspace.search(decode(payload)?)?)),
        ("prompt", "render") => {
            let mut fields = payload.as_object().expect("checked payload").clone();
            let context = fields
                .remove("context")
                .map(decode)
                .transpose()?
                .unwrap_or_default();
            workspace.render_prompt_with_context(decode(Value::Object(fields))?, context)
        }
        ("import", "inspect" | "validate") => {
            let path = payload
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供目录包或 ZIP 路径"))?;
            let limits = payload
                .get("limits")
                .map(|value| decode(value.clone()))
                .transpose()?
                .unwrap_or_default();
            workspace.inspect_package_observed(std::path::Path::new(path), &limits, observer)
        }
        ("import", "preview") => {
            let mut fields = payload.as_object().expect("checked payload").clone();
            if let Some(review) = fields.remove("review") {
                let key = review
                    .as_str()
                    .filter(|key| !key.is_empty())
                    .ok_or_else(|| Error::new("INVALID_INPUT", "请提供要核对的包内记录键"))?;
                let expected = fields
                    .remove("plan")
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .ok_or_else(|| Error::new("CONFIRMATION_REQUIRED", "请先生成导入预览"))?;
                return workspace.preview_import_record(
                    decode(Value::Object(fields))?,
                    key,
                    &expected,
                );
            }
            workspace.preview_import_observed(decode(Value::Object(fields))?, observer)
        }
        ("import", "apply") => {
            let operation = optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
            let mut fields = payload.as_object().expect("checked payload").clone();
            fields.remove("operation_id");
            let confirmed = fields
                .remove("plan")
                .and_then(|value| value.as_str().map(str::to_owned))
                .ok_or_else(|| {
                    Error::new("CONFIRMATION_REQUIRED", "请先生成预览并提供确认的计划指纹")
                })?;
            workspace.apply_import_observed(
                operation,
                decode(Value::Object(fields))?,
                confirmed,
                observer,
            )
        }
        ("import", "status") => Ok(json!(
            workspace.operation_status(id(&payload, "operation_id")?)?
        )),
        ("export", "preview") => preview_export_from_payload(workspace, payload, None),
        (
            "export",
            "package" | "markdown" | "markdown-objects" | "markdown-sections" | "html" | "json"
            | "csv",
        ) => {
            let mut payload = payload;
            if action != "package" {
                payload["format"] = json!(action.replace('-', "_"));
            }
            let plan = payload
                .as_object_mut()
                .expect("checked payload")
                .remove("plan")
                .map(decode::<String>)
                .transpose()?;
            workspace.export_reviewed(decode(payload)?, plan.as_deref())
        }
        ("task", "list") => Ok(json!(workspace.research_tasks()?)),
        ("task", "history") => Ok(json!(workspace.task_history(decode(payload)?)?)),
        ("task", "get") => Ok(json!(workspace.research_task(id(&payload, "id")?)?)),
        ("task", "preview" | "create") => {
            let operation = optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
            let mut fields = payload.as_object().expect("checked payload").clone();
            fields.remove("operation_id");
            if action == "preview" {
                return workspace.preview_task(operation, decode(Value::Object(fields))?);
            }
            let plan = fields.remove("plan").map(decode::<String>).transpose()?;
            Ok(json!(workspace.register_reviewed_task(
                operation,
                decode(Value::Object(fields))?,
                plan.as_deref()
            )?))
        }
        ("task", "close" | "cancel") => Ok(json!(
            workspace.close_task(id(&payload, "id")?, action == "cancel")?
        )),
        ("task", "export") => {
            let path = payload
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供任务包输出路径"))?;
            Ok(json!(workspace.export_task(
                id(&payload, "id")?,
                std::path::Path::new(path)
            )?))
        }
        ("attachment", "get") => {
            let id = id(&payload, "id")?;
            Ok(json!({"record": workspace.record(id)?, "asset": workspace.attachment_info(id)?}))
        }
        ("attachment", "location") => Ok(json!({
            "path": workspace.verified_attachment_location(id(&payload,"id")?)?,
        })),
        ("attachment", "references") => workspace.attachment_references(id(&payload, "id")?),
        ("attachment", "version-preview") => {
            let path = payload
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请选择新版本文件"))?;
            workspace.preview_attachment_version(id(&payload, "id")?, std::path::Path::new(path))
        }
        ("attachment", "version-apply") => workspace.apply_attachment_version(decode(payload)?),
        ("attachment", "reclaim-preview") => workspace.preview_asset_reclaim(),
        ("attachment", "reclaim-apply") => workspace.reclaim_assets(decode(payload)?),
        ("attachment", "folders") => Ok(json!(
            workspace.attachment_folders(id(&payload, "owner_id")?)?
        )),
        ("attachment", "preview") => workspace.attachment_preview(id(&payload, "id")?),
        ("reference", "duplicate") => {
            let fields = payload
                .get("fields")
                .and_then(Value::as_object)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供待匹配的文献字段"))?;
            workspace.read(|db, _| Ok(json!(crate::records::matching_reference(db, fields)?)))
        }
        ("reference", "catalogue") => workspace.reference_catalogue(decode(payload)?),
        ("reference", "candidates") => workspace.reference_candidates(decode(payload)?),
        ("reference", "connections") => workspace.reference_connections(decode(payload)?),
        ("reference", "bibliography-preview" | "bibliography-import" | "bibliography-export") => {
            let path = payload
                .get("path")
                .and_then(Value::as_str)
                .map(std::path::Path::new)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供文献文件路径"))?;
            match action {
                "bibliography-preview" => {
                    let choices = payload
                        .get("reference_choices")
                        .filter(|value| !value.is_null())
                        .map(|value| decode(value.clone()))
                        .transpose()?
                        .unwrap_or_default();
                    let fingerprint = payload.get("source_fingerprint").and_then(Value::as_str);
                    let reviewed_revision = decode(
                        payload
                            .get("reviewed_revision")
                            .cloned()
                            .unwrap_or(Value::Null),
                    )?;
                    workspace.bibliography_preview_with_choices(
                        path,
                        choices,
                        fingerprint,
                        reviewed_revision,
                    )
                }
                "bibliography-import" => {
                    let plan = payload
                        .get("plan")
                        .and_then(Value::as_str)
                        .ok_or_else(|| Error::new("INVALID_INPUT", "请先预览文献文件并提供计划"))?;
                    let operation =
                        optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
                    let choices = payload
                        .get("reference_choices")
                        .filter(|value| !value.is_null())
                        .map(|value| decode(value.clone()))
                        .transpose()?
                        .unwrap_or_default();
                    let fingerprint = payload.get("source_fingerprint").and_then(Value::as_str);
                    workspace.bibliography_import_with_choices(
                        path,
                        operation,
                        plan.to_owned(),
                        choices,
                        fingerprint,
                    )
                }
                _ => {
                    let format = crate::BibliographyFormat::for_path(path)?;
                    let ids = payload
                        .get("ids")
                        .filter(|value| !value.is_null())
                        .map(|value| decode(value.clone()))
                        .transpose()?;
                    let include_archived = payload
                        .get("include_archived")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    workspace.bibliography_export(path, format, ids, include_archived)
                }
            }
        }
        ("attachment", "add") => {
            let operation = optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
            workspace.add_attachments(operation, decode(payload)?)
        }
        ("attachment", "export") => {
            let id = id(&payload, "id")?;
            let path = payload
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供导出路径"))?;
            Ok(json!(
                workspace.export_attachment(id, std::path::Path::new(path))?
            ))
        }
        ("attachment", "export-many") => {
            let links: Vec<Uuid> = decode(payload.get("link_ids").cloned().unwrap_or(Value::Null))?;
            let path = payload
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供新目录路径"))?;
            workspace.export_attachment_links(
                id(&payload, "owner_id")?,
                links,
                std::path::Path::new(path),
            )
        }
        ("evaluation", "score") => Ok(json!(workspace.evaluation_score(id(&payload, "id")?)?)),
        ("evaluation", "history") => workspace.evaluation_history(decode(payload)?),
        ("evaluation", "detail") => workspace.evaluation_detail(id(&payload, "id")?),
        ("evaluation", "overview") => {
            let owner_ids: Option<Vec<Uuid>> = decode(payload["owner_ids"].clone())?;
            workspace.evaluation_overview_for(
                payload["role"].as_str().unwrap_or_default(),
                owner_ids.as_deref(),
            )
        }
        ("evaluation", "compare") => {
            let ids: Vec<Uuid> = decode(payload.get("ids").cloned().unwrap_or(Value::Null))?;
            workspace.compare_evaluations(&ids)
        }
        ("evaluation", "rank-changes") => {
            let ids: Vec<Uuid> = decode(payload.get("ids").cloned().unwrap_or(Value::Null))?;
            let baseline: Option<i64> =
                decode(payload.get("baseline").cloned().unwrap_or(Value::Null))?;
            let expect_revision: Option<i64> = decode(
                payload
                    .get("expect_workspace_revision")
                    .cloned()
                    .unwrap_or(Value::Null),
            )?;
            workspace.evaluation_rank_changes(&ids, baseline, expect_revision)
        }
        ("category", "tree-move-preview" | "tree-move-apply") => {
            let request = decode(payload.get("move").cloned().unwrap_or(Value::Null))?;
            if action == "tree-move-preview" {
                workspace.preview_tree_move(request)
            } else {
                let revision = payload
                    .get("expect_workspace_revision")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| Error::new("INVALID_INPUT", "请提供预览的工作区修订号"))?;
                let plan = payload
                    .get("plan")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::new("INVALID_INPUT", "请先预览移动"))?;
                let operation = optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
                workspace.apply_tree_move(operation, request, plan.into(), revision)
            }
        }
        ("evaluation", "template-default") => {
            let role = payload
                .get("role")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请指定方向或选题的评分类型"))?;
            workspace.read(|db, _| {
                let template = crate::templates::default_template(db, role, "score")?;
                Ok(json!({"template": template, "snapshot": crate::evaluation::score_snapshot(&template)}))
            })
        }
        ("evaluation", "set-current") => {
            let owner = id(&payload, "owner_id")?;
            let revision = payload
                .get("expect_revision")
                .and_then(Value::as_i64)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供对象修订号"))?;
            if payload.get("evaluation_id").is_none() {
                return Err(Error::new(
                    "INVALID_INPUT",
                    "请指定评估 ID，清空评分使用 null",
                ));
            }
            let evaluation = optional_id(&payload, "evaluation_id")?;
            let operation = optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
            workspace.select_evaluation(operation, owner, revision, evaluation)
        }
        ("template", "list") => Ok(json!(workspace.templates()?)),
        ("template", "get" | "export") => {
            let template_id = id(&payload, "id")?;
            let version = payload
                .get("version")
                .and_then(Value::as_u64)
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供模板版本"))?;
            let template = workspace
                .templates()?
                .into_iter()
                .find(|template| {
                    template.id == template_id && u64::from(template.version) == version
                })
                .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "没有找到指定模板版本"))?;
            Ok(json!(template))
        }
        ("template", "create-version") => {
            let operation = optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
            let template = payload
                .get("template")
                .cloned()
                .ok_or_else(|| Error::new("INVALID_INPUT", "请提供版本定义"))?;
            workspace.create_template_version(operation, decode(template)?)
        }
        ("template", "application-preview") => workspace.preview_content_template(
            id(&payload, "owner_id")?,
            id(&payload, "template_id")?,
            decode(payload["template_version"].clone())?,
        ),
        ("template", "apply-version") => run_single(
            workspace,
            &payload,
            json!({
                "action":"apply_template","id":id(&payload,"owner_id")?,"expect_revision":payload.get("expect_revision"),
                "template_id":id(&payload,"template_id")?,"template_version":payload.get("template_version"),
                "confirmed":payload.get("confirmed").and_then(Value::as_bool).unwrap_or(false),
            }),
        ),
        ("history", "list") => workspace.history(decode(payload)?),
        ("history", "import-list") => workspace.import_history(decode(payload)?),
        ("history", "import-detail") => workspace.import_history_detail_page(
            id(&payload, "operation_id")?,
            decode(payload.get("offset").cloned().unwrap_or(json!(0)))?,
            decode(payload.get("roots_only").cloned().unwrap_or(json!(false)))?,
        ),
        ("history", "get") => workspace.history_entry(id(&payload, "operation_id")?),
        ("history", "body") => {
            workspace.historical_body(id(&payload, "operation_id")?, id(&payload, "record_id")?)
        }
        ("history", "body-by-hash") => Ok(json!(
            workspace.historical_body_by_hash(
                id(&payload, "record_id")?,
                payload
                    .get("body_hash")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::new("INVALID_INPUT", "须指定正文散列"))?,
            )?
        )),
        ("history", "restore-body") => {
            let baseline = payload.get("expect_body_hash").cloned().ok_or_else(|| {
                Error::new("INVALID_INPUT", "请提供当前正文散列，未登记时传入 null")
            })?;
            workspace.restore_historical_body(
                optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4),
                id(&payload, "batch_id")?,
                id(&payload, "record_id")?,
                decode(baseline)?,
            )
        }
        ("history", "preview-undo") => workspace.preview_undo(id(&payload, "batch_id")?),
        ("history", "trash-purge-preview") => Ok(json!(
            workspace.preview_trash_purge(id(&payload, "batch_id")?)?
        )),
        ("history", "trash-purge-apply") => {
            let revision = payload
                .get("expect_workspace_revision")
                .and_then(Value::as_i64)
                .ok_or_else(|| {
                    Error::new("CONFIRMATION_REQUIRED", "请提供永久清理预览的工作区版本")
                })?;
            workspace.apply_trash_purge(
                optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4),
                id(&payload, "batch_id")?,
                revision,
                payload
                    .get("confirmation")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )
        }
        ("history", "undo") => {
            let batch = id(&payload, "batch_id")?;
            let revision = payload
                .get("expect_workspace_revision")
                .and_then(Value::as_i64)
                .ok_or_else(|| Error::new("CONFIRMATION_REQUIRED", "请提供撤销预览的工作区版本"))?;
            workspace.apply_undo(
                optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4),
                batch,
                revision,
                payload.get("confirmed") == Some(&Value::Bool(true)),
            )
        }
        ("reference", "link-many") => crate::links::link_references(workspace, payload),
        (group @ ("attachment" | "resource" | "reference"), "link") => {
            let owner = workspace.record(id(&payload, "owner_id")?)?;
            let target = id(&payload, "id")?;
            let mut fields = payload
                .get("fields")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            fields.extend(crate::batch::into_fields(json!({
                "from_id":owner.id,"from_type":owner.kind,"to_id":target,"to_type":group,
                "relation_type":format!("{group}_link"),
            }))?);
            run_single(
                workspace,
                &payload,
                json!({"action":"create","kind":"relation","fields":fields}),
            )
        }
        ("attachment" | "resource" | "reference", "unlink") | ("relation", "remove") => {
            let id = id(&payload, "id")?;
            if workspace.record(id)?.kind != Kind::Relation {
                return Err(Error::new(
                    "RECORD_KIND_MISMATCH",
                    "解除关联需要指定关联记录 ID",
                ));
            }
            run_single(
                workspace,
                &payload,
                json!({"action":"delete","id":id,"expect_revision":payload.get("expect_revision"),
                "confirmed":payload.get("confirmed").and_then(Value::as_bool).unwrap_or(false)}),
            )
        }
        ("batch", "preview") => workspace.preview_batch(payload),
        ("batch", "apply") => {
            let operation = optional_id(&payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
            let mut request = payload;
            request
                .as_object_mut()
                .expect("checked payload")
                .remove("operation_id");
            workspace.apply_batch(operation, request)
        }
        ("batch", "status") => Ok(json!(
            workspace.operation_status(id(&payload, "operation_id")?)?
        )),
        (group, "list") if group_kind(group).is_some() => {
            let mut query: RecordQuery = decode(payload)?;
            query.kind = group_kind(group);
            Ok(json!(workspace.list_records(query)?))
        }
        (group, "get") if group_kind(group).is_some() => {
            let record = workspace.record(id(&payload, "id")?)?;
            if Some(record.kind) != group_kind(group) {
                return Err(Error::new("RECORD_KIND_MISMATCH", "对象类型与命令不符"));
            }
            Ok(json!(record))
        }
        ("topic" | "reference", "search") => {
            let mut query: crate::SearchQuery = decode(payload)?;
            query.kind = group_kind(group);
            Ok(json!(workspace.search(query)?))
        }
        (group, "add" | "create") if group_kind(group).is_some() => {
            let kind = group_kind(group).ok_or_else(|| unsupported(command))?;
            let mut mutation = json!({
                "action": "create", "kind": kind, "id": payload.get("id"),
                "fields": payload.get("fields").cloned().unwrap_or_else(|| json!({})),
                "body": payload.get("body"),
            });
            if let Some(unclassified) = payload.get("unclassified") {
                mutation["unclassified"] = unclassified.clone();
            }
            run_single(workspace, &payload, mutation)
        }
        (group, "update" | "set-content" | "move" | "archive" | "delete" | "restore")
            if group_kind(group).is_some() =>
        {
            let record = workspace.record(id(&payload, "id")?)?;
            if Some(record.kind) != group_kind(group) {
                return Err(Error::new("RECORD_KIND_MISMATCH", "对象类型与命令不符"));
            }
            let expected = payload.get("expect_revision");
            let command = match action {
                "update" | "set-content" => {
                    let mut mutation = json!({
                        "action": "update", "id": record.id, "expect_revision": expected,
                        "fields": payload.get("fields").cloned().unwrap_or_else(|| json!({})),
                        "body": payload.get("body"),
                    });
                    if let Some(hash) = payload.get("expect_body_hash") {
                        mutation["expect_body_hash"] = hash.clone();
                    }
                    mutation
                }
                "move" => {
                    let mut mutation = json!({
                        "action": "move", "id": record.id, "expect_revision": expected,
                        "parent_id": payload.get("parent_id"), "sort_order": payload.get("sort_order"),
                    });
                    if let Some(unclassified) = payload.get("unclassified") {
                        mutation["unclassified"] = unclassified.clone();
                    }
                    mutation
                }
                "archive" => json!({
                    "action": "archive", "id": record.id, "expect_revision": expected,
                    "archived": payload.get("archived").and_then(Value::as_bool).unwrap_or(true),
                }),
                "delete" => {
                    let mut mutation = json!({
                        "action": "delete", "id": record.id, "expect_revision": expected,
                        "confirmed": payload.get("confirmed").and_then(Value::as_bool).unwrap_or(false),
                    });
                    if let Some(disposition) = payload.get("attachment_disposition") {
                        mutation["attachment_disposition"] = disposition.clone();
                    }
                    if let Some(token) = payload.get("attachment_usage_token") {
                        mutation["attachment_usage_token"] = token.clone();
                    }
                    if let Some(keep_children) = payload.get("keep_children_unclassified") {
                        mutation["keep_children_unclassified"] = keep_children.clone();
                    }
                    mutation
                }
                _ => {
                    let mut mutation = json!({
                        "action": "restore", "id": record.id, "expect_revision": expected,
                        "descendants": payload.get("descendants").and_then(Value::as_bool).unwrap_or(false),
                        "parent_id": payload.get("parent_id"),
                        "to_root": payload.get("to_root").cloned().unwrap_or(Value::Bool(false)),
                        "unclassified": payload.get("unclassified").cloned().unwrap_or(Value::Bool(false)),
                    });
                    if let Some(id) = payload.get("keep_in_trash_relation_id") {
                        mutation["keep_in_trash_relation_id"] = id.clone();
                    }
                    mutation
                }
            };
            run_single(workspace, &payload, command)
        }
        _ => Err(unsupported(command)),
    }
}

pub(crate) fn decode<T: DeserializeOwned>(payload: Value) -> Result<T> {
    serde_json::from_value(payload).map_err(|error| Error::new("INVALID_INPUT", error.to_string()))
}

pub(crate) fn id(payload: &Value, key: &str) -> Result<Uuid> {
    optional_id(payload, key)?.ok_or_else(|| Error::new("INVALID_INPUT", format!("请提供 {key}")))
}

pub(crate) fn optional_id(payload: &Value, key: &str) -> Result<Option<Uuid>> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            .map(Some)
            .ok_or_else(|| Error::new("INVALID_INPUT", format!("{key} 不是有效 UUID"))),
    }
}

fn group_kind(group: &str) -> Option<Kind> {
    serde_json::from_value(json!(group)).ok()
}

fn get_markdown(workspace: &Workspace, group: &str, payload: &Value) -> Result<Value> {
    let id = id(payload, "id")?;
    let record = workspace.record(id)?;
    if Some(record.kind) != group_kind(group) {
        return Err(Error::new("RECORD_KIND_MISMATCH", "对象类型与命令不符"));
    }
    let markdown = if payload.get("register_external").and_then(Value::as_bool) == Some(false) {
        workspace.markdown(id)?
    } else {
        workspace.register_external_markdown(id)?
    };
    let mut response = json!(markdown);
    if payload["check_unregistered"] == true && markdown.state == "unregistered" {
        response["unregistered_file"] = json!(workspace.read(|db, _| {
            let current = crate::records::require_record(db, id)?;
            workspace.unregistered_body_path(db, &current)
        })?);
    }
    Ok(response)
}

fn run_single(workspace: &Workspace, payload: &Value, command: Value) -> Result<Value> {
    let request = json!({
        "expect_workspace_revision": payload.get("expect_workspace_revision"),
        "operations": [command],
    });
    if payload
        .get("preview")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        workspace.preview_batch(request)
    } else {
        let operation = optional_id(payload, "operation_id")?.unwrap_or_else(Uuid::new_v4);
        workspace.apply_batch(operation, request)
    }
}

fn unsupported(command: &str) -> Error {
    Error::new("UNKNOWN_COMMAND", format!("未知命令：{command}"))
}

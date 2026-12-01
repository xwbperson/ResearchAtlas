use research_core::{ImportRequest, Kind, RecordQuery, ReferenceChoice, TaskOptions, Workspace};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

fn direction(workspace: &Workspace, id: Uuid, name: &str) {
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"create","kind":"category","id":id,"fields":{"role":"direction","title":name}}
    ]})).unwrap();
}

#[test]
fn direction_task_return_uses_the_registered_template_for_implicit_new_nodes() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("工作区"), "领域探索").unwrap();
    let parent = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":parent,"fields":{"role":"branch","title":"实验领域"}}
    ]})).unwrap();

    for (title, include_sections) in [("只新增目录", false), ("新增方向及提纲", true)] {
        let task = ws
            .register_task(
                Uuid::new_v4(),
                serde_json::from_value(json!({"target_id":parent,"create_directions":true,
                    "topic_markdown":include_sections}))
                .unwrap(),
            )
            .unwrap();
        let payload = serde_json::to_value(&task.payload).unwrap();
        let template = &payload["scope"]["template_choices"]["direction"];
        let target = Uuid::new_v4();
        let package = temp.path().join(title);
        task_result(
            &package,
            task.payload.workspace_id,
            task.payload.task_id,
            "direction",
            json!([{"local":"new_direction"}]),
            json!([{"op":"create","kind":"category","record_key":"new_direction","id":target,
                "fields":{"role":"direction","title":title,"parent":{"id":parent}}}]),
        );
        let options = request(json!({"path":package}));
        let preview = ws.preview_import(options.clone()).unwrap();
        assert!(ws.record(target).is_err());
        ws.apply_import(
            Uuid::new_v4(),
            options,
            preview["plan"].as_str().unwrap().into(),
        )
        .unwrap();
        let saved = ws.record(target).unwrap();
        assert_eq!(saved.scope_id, Some(parent));
        assert_eq!(saved.fields["content_template_id"], template["id"]);
        assert_eq!(
            saved.fields["content_template_version"],
            template["version"]
        );
        let sections = ws
            .list_records(RecordQuery {
                scope_id: Some(target),
                kind: Some(Kind::Section),
                ..Default::default()
            })
            .unwrap()
            .items;
        assert_eq!(sections.len(), if include_sections { 17 } else { 0 });
        assert!(sections.iter().all(|section| section.body_path.is_none()));
    }
}

#[test]
fn task_return_updates_only_selected_target_fields_against_the_registered_revision() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("工作区"), "任务属性回写").unwrap();
    let target = Uuid::new_v4();
    direction(&ws, target, "方向");
    let original = ws.record(target).unwrap();
    let options: TaskOptions =
        serde_json::from_value(json!({"target_id":target,"update_target_fields":["summary"]}))
            .unwrap();
    let mut invalid = options.clone();
    invalid.update_target_fields.insert("attention".into());
    assert_eq!(
        ws.register_task(Uuid::new_v4(), invalid).unwrap_err().code,
        "INVALID_INPUT"
    );
    let task = ws.register_task(Uuid::new_v4(), options).unwrap();
    let result = |name: &str, revision, fields: Value| {
        let path = temp.path().join(name);
        task_result(
            &path,
            task.payload.workspace_id,
            task.payload.task_id,
            "update",
            json!([{"local":"direction"}]),
            json!([{"record_key":"direction","kind":"category","op":"update","id":target,
                "expect_revision":revision,"fields":fields}]),
        );
        request(json!({"path":path}))
    };
    let excessive = result(
        "含未经授权字段",
        original.revision,
        json!({"summary":"拟议简介","keywords":["未授权"]}),
    );
    assert_import_rejected(&ws, excessive, "TASK_SCOPE_VIOLATION");
    assert_eq!(ws.record(target).unwrap(), original);

    let authorized = result("只回写简介", original.revision, json!({"summary":"新简介"}));
    let preview = ws.preview_import(authorized.clone()).unwrap();
    ws.apply_import(
        Uuid::new_v4(),
        authorized,
        preview["plan"].as_str().unwrap().into(),
    )
    .unwrap();
    let updated = ws.record(target).unwrap();
    assert_eq!(updated.fields["summary"], "新简介");
    assert_eq!(
        updated.fields.get("keywords"),
        original.fields.get("keywords")
    );
    let stale = result(
        "刷新基线",
        updated.revision,
        json!({"summary":"另一个简介"}),
    );
    assert_import_rejected(&ws, stale, "REVISION_CONFLICT");
    assert_eq!(ws.record(target).unwrap(), updated);
}

fn result_package(
    path: &Path,
    workspace: Uuid,
    task: Uuid,
    root: Uuid,
    actual_direction: Uuid,
    title: &str,
) {
    task_result(
        path,
        workspace,
        task,
        "direction",
        json!([{"id":root}]),
        json!([
            {"record_key":"candidate","kind":"topic","op":"create","fields":{"title":title,"direction":{"id":actual_direction}}}
        ]),
    );
}

fn task_result(path: &Path, workspace: Uuid, task: Uuid, kind: &str, roots: Value, records: Value) {
    std::fs::create_dir(path).unwrap();
    let manifest = json!({
        "format":"research-topic-package", "schema_version":"1.0",
        "package_id":Uuid::new_v4(), "package_type":kind, "title":"调研结果",
        "created_at":"2026-11-26T00:00:00Z", "source":{"kind":"ai","task_id":task},
        "source_workspace_id":workspace, "roots":roots,
        "target_hint":null, "records_file":"records.json", "omitted":[],
    });
    std::fs::write(
        path.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::write(
        path.join("records.json"),
        serde_json::to_vec_pretty(&json!({"records":records})).unwrap(),
    )
    .unwrap();
}

fn assert_import_rejected(workspace: &Workspace, options: ImportRequest, error: &str) {
    use sha2::{Digest, Sha256};
    let before = workspace.info().unwrap();
    assert_eq!(
        workspace.preview_import(options.clone()).unwrap_err().code,
        error
    );
    let source = workspace
        .inspect_package(&options.path, &options.limits)
        .unwrap();
    let matched_plan = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&json!([
                before.workspace_id,
                before.workspace_revision,
                source["fingerprint"],
                options
            ]))
            .unwrap()
        )
    );
    let operation = Uuid::new_v4();
    assert_eq!(
        workspace
            .apply_import(operation, options, matched_plan)
            .unwrap_err()
            .code,
        error
    );
    assert_eq!(workspace.info().unwrap(), before);
    assert!(workspace.operation_status(operation).unwrap().is_none());
}

#[test]
fn a_task_evaluation_checks_the_exact_template_and_its_embedded_reference_endpoints() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("评分任务验收"), "评分任务").unwrap();
    let target = Uuid::new_v4();
    let allowed = Uuid::new_v4();
    let unrelated = Uuid::new_v4();
    direction(&ws, target, "目标方向");
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"reference","id":allowed,"fields":{"type":"article","title":"授权依据"}},
        {"action":"create","kind":"reference","id":unrelated,"fields":{"type":"article","title":"无关的已有依据"}}
    ]})).unwrap();
    let defaults = ws.templates().unwrap();
    let direction_score = defaults
        .iter()
        .find(|item| item.kind == "score" && item.applicable_to == ["direction"])
        .unwrap();
    let topic_score = defaults
        .iter()
        .find(|item| item.kind == "score" && item.applicable_to == ["topic"])
        .unwrap();
    let score_id = Uuid::new_v4();
    for version in [1, 2] {
        research_core::dispatch(
            &ws,
            "template create-version",
            json!({"template":{
                "id":score_id,"version":version,"kind":"score","title":"自定义方向评估",
                "applicable_to":["direction"],"definition":direction_score.definition,
            }}),
        )
        .unwrap();
    }
    let invalid = serde_json::from_value(json!({"target_id":target,"include_evaluations":true,
        "score_templates":{"direction":{"id":topic_score.id,"version":topic_score.version}}}))
    .unwrap();
    assert_eq!(
        ws.register_task(Uuid::new_v4(), invalid).unwrap_err().code,
        "INVALID_TEMPLATE"
    );
    let task = ws
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({
                "target_id":target,"include_evaluations":true,"read_only_refs":[allowed],
                "score_templates":{"direction":{"id":score_id,"version":1}}
            }))
            .unwrap(),
        )
        .unwrap();
    let template = ws
        .templates()
        .unwrap()
        .into_iter()
        .find(|item| item.id == score_id && item.version == 1)
        .unwrap();
    let manifest = serde_json::to_value(&task.payload).unwrap();
    assert_eq!(
        manifest["scope"]["template_choices"]["score/direction"],
        json!({"id":score_id,"version":1})
    );
    assert!(
        manifest["scope"]["template_choices"]
            .get("score/topic")
            .is_none()
    );
    assert!(task.prompt.contains("自定义方向评估"));
    let dimensions = &template.definition["dimensions"];
    let row = |name: &str, template_id: Uuid, version: u32, reference_id: Uuid| {
        let path = temp.path().join(name);
        task_result(
            &path,
            task.payload.workspace_id,
            task.payload.task_id,
            "direction",
            json!([{"id":target}]),
            json!([
                {"record_key":"score","op":"create","kind":"evaluation","fields":{
                    "owner":{"id":target},"owner_type":"category","owner_role_at_evaluation":"direction",
                    "template_snapshot":{"template_id":template_id,"version":version,"title":template.title,"dimensions":dimensions},
                    "scores":[{"dimension_key":dimensions[0]["key"],"value":dimensions[0]["min"],"evidence_refs":[{"id":reference_id}]}]
                }}
            ]),
        );
        request(json!({"path":path}))
    };
    assert_import_rejected(
        &ws,
        row("未授权依据", template.id, template.version, unrelated),
        "TASK_SCOPE_VIOLATION",
    );
    assert_import_rejected(
        &ws,
        row(
            "未授权模板",
            direction_score.id,
            direction_score.version,
            allowed,
        ),
        "TASK_SCOPE_VIOLATION",
    );
    assert_import_rejected(
        &ws,
        row("未授权模板版本", template.id, template.version + 1, allowed),
        "TASK_SCOPE_VIOLATION",
    );
    let good = row("合法的候选评估", template.id, template.version, allowed);
    let preview = ws.preview_import(good.clone()).unwrap();
    let accepted = ws
        .apply_import(
            Uuid::new_v4(),
            good,
            preview["plan"].as_str().unwrap().to_owned(),
        )
        .unwrap();
    assert_eq!(accepted["changed"], true);
    let candidate: Uuid =
        serde_json::from_value(accepted["data"]["report"]["records"][0]["target"]["id"].clone())
            .unwrap();
    assert_eq!(
        ws.record(candidate).unwrap().fields["scores"][0]["evidence_reference_ids"],
        json!([allowed])
    );
    assert!(
        ws.record(target)
            .unwrap()
            .fields
            .get("current_evaluation_id")
            .is_none_or(Value::is_null)
    );
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn original_task_checks_the_actual_plan_and_uses_its_saved_section_baseline() {
    use research_core::{Kind, RecordQuery};
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("授权计划"), "计划范围验收").unwrap();
    let target = Uuid::new_v4();
    let elsewhere = Uuid::new_v4();
    let shared = Uuid::new_v4();
    direction(&ws, target, "原任务方向");
    direction(&ws, elsewhere, "范围外方向");
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[{"action":"create","kind":"reference","id":shared,
        "fields":{"title":"共享文献","doi":"10.0000/scope","type":"article","verification_status":"verified","abstract":"已核验的本地摘录"}}]})).unwrap();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"section","fields":{"owner_id":target,"owner_type":"category","key":"frontier","title":"前沿进展"}}
    ]})).unwrap();
    let original_shared = ws.record(shared).unwrap();
    let frontier = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(target),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["key"] == "frontier")
        .unwrap();
    let task = ws
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({"target_id":target,"create_topics":true,
        "include_references":true,"read_only_refs":[shared],"update_sections":[frontier.id]}))
            .unwrap(),
        )
        .unwrap();
    let task_id = task.payload.task_id;
    let workspace_id = task.payload.workspace_id;
    let content = serde_json::to_value(&task.payload).unwrap();
    assert_eq!(
        content["baseline"][frontier.id.to_string()]["body_hash"],
        json!(frontier.body_hash)
    );

    let mixed = temp.path().join("合法与越界选题混合");
    task_result(
        &mixed,
        workspace_id,
        task_id,
        "direction",
        json!([{"id":target}]),
        json!([
            {"record_key":"legal","kind":"topic","op":"create","fields":{"title":"合法选题","direction":{"id":target}}},
            {"record_key":"out_of_scope","kind":"topic","op":"create","fields":{"title":"越界选题","direction":{"id":elsewhere}}}
        ]),
    );
    let all = request(json!({"path":mixed}));
    let failure = ws.preview_import(all.clone()).unwrap_err();
    assert_eq!(failure.details["record_key"], "out_of_scope");
    assert_import_rejected(&ws, all, "TASK_SCOPE_VIOLATION");
    let narrowed = request(json!({"path":mixed,"skip_records":["out_of_scope"]}));
    let plan = ws.preview_import(narrowed.clone()).unwrap();
    assert!(
        plan["report"]["omitted"]
            .as_array()
            .unwrap()
            .contains(&json!({
                "record_key":"out_of_scope", "reason":"explicitly_excluded"
            }))
    );
    let returned = Uuid::new_v4();
    ws.apply_import(
        returned,
        narrowed,
        plan["plan"].as_str().unwrap().to_owned(),
    )
    .unwrap();
    assert_eq!(ws.info().unwrap().topic_count, 1);

    let new_link = temp.path().join("篡改外部映射");
    task_result(
        &new_link,
        workspace_id,
        task_id,
        "selection",
        json!([{"id":target}]),
        json!([
            {"record_key":"relation","kind":"relation","op":"create","fields":{"from":{"id":target},"from_type":"category",
                "to":{"id":shared},"to_type":"reference","relation_type":"reference_link"}}
        ]),
    );
    assert_import_rejected(
        &ws,
        request(json!({"path":new_link,"external_map":{(target.to_string()):elsewhere}})),
        "TASK_SCOPE_VIOLATION",
    );

    let override_paper = temp.path().join("共享文献快照覆盖");
    task_result(
        &override_paper,
        workspace_id,
        task_id,
        "selection",
        json!([{"id":target},{"local":"paper"}]),
        json!([
            {"record_key":"paper","id":shared,"kind":"reference","op":"snapshot","fields":{"type":"article","title":"共享文献",
                "abstract":"拟覆盖的外部摘录","content_template":{"template":{"id":original_shared.fields["content_template_id"]},
                    "version":original_shared.fields["content_template_version"]},"sections_complete":true}}
        ]),
    );
    assert_import_rejected(
        &ws,
        request(json!({"path":override_paper,"snapshot_fields":{"paper":["abstract"]}})),
        "TASK_SCOPE_VIOLATION",
    );
    assert_eq!(ws.record(shared).unwrap(), original_shared);

    let update = |name: &str, revision: i64, hash: Value, body: &str| {
        let path = temp.path().join(name);
        task_result(
            &path,
            workspace_id,
            task_id,
            "update",
            json!([{"id":target},{"local":"frontier"}]),
            json!([
                {"record_key":"frontier","id":frontier.id,"kind":"section","op":"update","expect_revision":revision,"expect_body_hash":hash,
                    "fields":{"body_file":"frontier.md","content_status":"organized"}}
            ]),
        );
        std::fs::write(path.join("frontier.md"), body).unwrap();
        request(json!({"path":path}))
    };
    let first = update(
        "原始授权更新",
        frontier.revision,
        json!(frontier.body_hash),
        "原任务授权的正文",
    );
    let preview = ws.preview_import(first.clone()).unwrap();
    let update_receipt = Uuid::new_v4();
    ws.apply_import(
        update_receipt,
        first,
        preview["plan"].as_str().unwrap().to_owned(),
    )
    .unwrap();
    let updated = ws.markdown(frontier.id).unwrap();
    let newer = update(
        "伪装成新基线",
        updated.record.revision,
        json!(updated.record.body_hash),
        "不可刷新任务原基线",
    );
    assert_import_rejected(&ws, newer, "REVISION_CONFLICT");
    assert_eq!(ws.markdown(frontier.id).unwrap().body, updated.body);
    let backup = temp.path().join("保留任务回执.zip");
    ws.backup(&backup).unwrap();
    let reopened = Workspace::restore_backup(&backup, &temp.path().join("原身份恢复")).unwrap();
    let record = reopened.research_task(task_id).unwrap();
    assert_eq!(record.status, "open");
    assert!(record.returns.contains(&returned) && record.returns.contains(&update_receipt));
    let clone = ws.clone_to(&temp.path().join("不继承授权")).unwrap();
    assert_eq!(
        clone.research_task(task_id).unwrap_err().code,
        "TASK_NOT_FOUND"
    );
    assert!(ws.doctor().unwrap().healthy);
}

fn request(value: Value) -> ImportRequest {
    serde_json::from_value(value).unwrap()
}

#[test]
fn task_return_resolves_duplicate_references_without_attachments() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("工作区"), "任务去重").unwrap();
    let target = Uuid::new_v4();
    direction(&ws, target, "方向");
    let task = ws
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({
                "target_id":target,"include_references":true
            }))
            .unwrap(),
        )
        .unwrap();
    let result = temp.path().join("任务结果");
    task_result(
        &result,
        task.payload.workspace_id,
        task.payload.task_id,
        "direction",
        json!([{"id":target}]),
        json!([
            {"record_key":"paper_a","kind":"reference","op":"create","fields":{
                "title":"第一条书目","type":"article","doi":"10.0000/task"}},
            {"record_key":"paper_b","kind":"reference","op":"create","fields":{
                "title":"第二条书目","type":"article","doi":"10.0000/task"}},
            {"record_key":"link_a","kind":"relation","op":"create","fields":{
                "relation_type":"reference_link","from":{"id":target},"from_type":"category",
                "to":{"local":"paper_a"},"to_type":"reference"}},
            {"record_key":"link_b","kind":"relation","op":"create","fields":{
                "relation_type":"reference_link","from":{"id":target},"from_type":"category",
                "to":{"local":"paper_b"},"to_type":"reference"}}
        ]),
    );
    let mut options = request(json!({"path":result}));
    let conflict = ws.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    options.reference_choices.insert(
        "paper_b".into(),
        ReferenceChoice::ReusePackage {
            record_key: "paper_a".into(),
            keep_incoming_pdfs: true,
        },
    );
    let plan = ws.preview_import(options.clone()).unwrap();
    ws.apply_import(
        Uuid::new_v4(),
        options,
        plan["plan"].as_str().unwrap().into(),
    )
    .unwrap();
    assert_eq!(ws.info().unwrap().reference_count, 1);
    let references = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(references[0].fields["title"], "第一条书目");
}

fn task_paper_package(
    path: &Path,
    workspace: Uuid,
    task: Uuid,
    target: Uuid,
    title: &str,
    pdf: &[u8],
) {
    task_result(
        path,
        workspace,
        task,
        "direction",
        json!([{"id":target}]),
        json!([
            {"record_key":"paper","kind":"reference","op":"create","fields":{
                "title":title,"type":"article","authors":["Author"],"year":2024}},
            {"record_key":"citation","kind":"relation","op":"create","fields":{
                "relation_type":"reference_link","from":{"id":target},"from_type":"category",
                "to":{"local":"paper"},"to_type":"reference"}},
            {"record_key":"pdf","kind":"attachment","op":"create","fields":{
                "display_name":"paper.pdf","asset_file":"assets/paper.pdf"}},
            {"record_key":"pdf_link","kind":"relation","op":"create","fields":{
                "relation_type":"attachment_link","from":{"local":"paper"},"from_type":"reference",
                "to":{"local":"pdf"},"to_type":"attachment"}}
        ]),
    );
    std::fs::create_dir(path.join("assets")).unwrap();
    std::fs::write(path.join("assets/paper.pdf"), pdf).unwrap();
}

#[test]
fn task_return_can_reuse_a_new_package_reference_and_its_attachment() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("工作区"), "任务附件去重").unwrap();
    let target = Uuid::new_v4();
    direction(&ws, target, "方向");
    let task = ws
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({
                "target_id":target,"include_references":true,"include_reference_attachments":true
            }))
            .unwrap(),
        )
        .unwrap();
    let path = temp.path().join("任务结果");
    let bytes = b"%PDF-1.4\n% shared task paper\n%%EOF\n";
    task_paper_package(
        &path,
        task.payload.workspace_id,
        task.payload.task_id,
        target,
        "第一条书目",
        bytes,
    );
    let records_path = path.join("records.json");
    let mut records: Value =
        serde_json::from_slice(&std::fs::read(&records_path).unwrap()).unwrap();
    records["records"].as_array_mut().unwrap().extend([
        json!({"record_key":"paper_b","kind":"reference","op":"create","fields":{
            "title":"第二条书目","type":"article","authors":["Author"],"year":2024}}),
        json!({"record_key":"cite_b","kind":"relation","op":"create","fields":{
            "relation_type":"reference_link","from":{"id":target},"from_type":"category",
            "to":{"local":"paper_b"},"to_type":"reference"}}),
        json!({"record_key":"file_b","kind":"attachment","op":"create","fields":{
            "display_name":"renamed.pdf","asset_file":"assets/renamed.pdf"}}),
        json!({"record_key":"pdf_b","kind":"relation","op":"create","fields":{
            "relation_type":"attachment_link","from":{"local":"paper_b"},"from_type":"reference",
            "to":{"local":"file_b"},"to_type":"attachment"}}),
    ]);
    std::fs::write(&records_path, serde_json::to_vec_pretty(&records).unwrap()).unwrap();
    std::fs::write(path.join("assets/renamed.pdf"), bytes).unwrap();
    let mut options = request(json!({"path":path}));
    let conflict = ws.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    options.reference_choices.insert(
        "paper_b".into(),
        ReferenceChoice::ReusePackage {
            record_key: "paper".into(),
            keep_incoming_pdfs: true,
        },
    );
    let plan = ws.preview_import(options.clone()).unwrap();
    ws.apply_import(
        Uuid::new_v4(),
        options,
        plan["plan"].as_str().unwrap().into(),
    )
    .unwrap();
    assert_eq!(ws.info().unwrap().reference_count, 1);
    assert_eq!(
        ws.list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .len(),
        1
    );
}

#[test]
fn task_reference_attachments_require_authority_and_keep_shared_reuse_read_only() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("工作区"), "论文回写").unwrap();
    let first_target = Uuid::new_v4();
    let second_target = Uuid::new_v4();
    direction(&ws, first_target, "第一个方向");
    direction(&ws, second_target, "第二个方向");
    let pdf = b"%PDF-1.4\n% task attachment\n%%EOF\n";
    let create_task = |target, attachments| {
        ws.register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({"target_id":target,"include_references":true,
            "include_reference_attachments":attachments}))
            .unwrap(),
        )
        .unwrap()
    };
    let denied_task = create_task(first_target, false);
    let denied = temp.path().join("未授权附件");
    task_paper_package(
        &denied,
        denied_task.payload.workspace_id,
        denied_task.payload.task_id,
        first_target,
        "论文",
        pdf,
    );
    assert_import_rejected(&ws, request(json!({"path":denied})), "TASK_SCOPE_VIOLATION");

    let allowed_task = create_task(first_target, true);
    let allowed = temp.path().join("授权附件");
    task_paper_package(
        &allowed,
        allowed_task.payload.workspace_id,
        allowed_task.payload.task_id,
        first_target,
        "论文",
        pdf,
    );
    let allowed_request = request(json!({"path":allowed}));
    let plan = ws.preview_import(allowed_request.clone()).unwrap();
    ws.apply_import(
        Uuid::new_v4(),
        allowed_request,
        plan["plan"].as_str().unwrap().into(),
    )
    .unwrap();
    let reference = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let original = ws.record(reference.id).unwrap();
    let hash = format!("{:x}", Sha256::digest(pdf));
    assert_eq!(
        std::fs::read(
            ws.root()
                .join(format!("assets/sha256/{}/{hash}", &hash[..2]))
        )
        .unwrap(),
        pdf
    );

    let second_task = create_task(second_target, true);
    let duplicate = temp.path().join("相同文件不同题名");
    task_paper_package(
        &duplicate,
        second_task.payload.workspace_id,
        second_task.payload.task_id,
        second_target,
        "另一标题",
        pdf,
    );
    let mut duplicate_request = request(json!({"path":duplicate}));
    let conflict = ws.preview_import(duplicate_request.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    assert_eq!(conflict.details["conflicts"][0]["read_only_reuse"], true);
    duplicate_request.reference_choices.insert(
        "paper".into(),
        ReferenceChoice::Reuse {
            id: reference.id,
            keep_incoming_pdfs: false,
        },
    );
    let plan = ws.preview_import(duplicate_request.clone()).unwrap();
    ws.apply_import(
        Uuid::new_v4(),
        duplicate_request,
        plan["plan"].as_str().unwrap().into(),
    )
    .unwrap();
    assert_eq!(ws.record(reference.id).unwrap(), original);
    assert_eq!(ws.info().unwrap().reference_count, 1);
    assert_eq!(
        ws.list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .len(),
        1
    );

    let third_target = Uuid::new_v4();
    direction(&ws, third_target, "第三个方向");
    let third_task = create_task(third_target, true);
    let changed = temp.path().join("已有文献的新附件");
    task_paper_package(
        &changed,
        third_task.payload.workspace_id,
        third_task.payload.task_id,
        third_target,
        "论文",
        b"%PDF-1.4\n% different attachment\n%%EOF\n",
    );
    let mut changed_request = request(json!({"path":changed}));
    assert_eq!(
        ws.preview_import(changed_request.clone()).unwrap_err().code,
        "REFERENCE_REVIEW_REQUIRED"
    );
    changed_request.reference_choices.insert(
        "paper".into(),
        ReferenceChoice::Reuse {
            id: reference.id,
            keep_incoming_pdfs: true,
        },
    );
    assert_eq!(
        ws.preview_import(changed_request.clone()).unwrap_err().code,
        "INVALID_IMPORT_OPTIONS"
    );
    changed_request.reference_choices.insert(
        "paper".into(),
        ReferenceChoice::Reuse {
            id: reference.id,
            keep_incoming_pdfs: false,
        },
    );
    let plan = ws.preview_import(changed_request.clone()).unwrap();
    ws.apply_import(
        Uuid::new_v4(),
        changed_request,
        plan["plan"].as_str().unwrap().into(),
    )
    .unwrap();
    assert_eq!(ws.record(reference.id).unwrap(), original);
    assert_eq!(
        ws.list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .len(),
        1
    );
    let current = ws.record(reference.id).unwrap();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{
            "action":"archive","id":reference.id,"expect_revision":current.revision,"archived":true
        }]}),
    )
    .unwrap();
    let archived = ws.record(reference.id).unwrap();
    let fourth_target = Uuid::new_v4();
    direction(&ws, fourth_target, "第四个方向");
    let fourth_task = create_task(fourth_target, true);
    let archived_source = temp.path().join("复用已归档论文");
    task_paper_package(
        &archived_source,
        fourth_task.payload.workspace_id,
        fourth_task.payload.task_id,
        fourth_target,
        "论文",
        pdf,
    );
    let mut archived_request = request(json!({"path":archived_source}));
    let conflict = ws.preview_import(archived_request.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    assert_eq!(conflict.details["conflicts"][0]["read_only_reuse"], true);
    assert!(
        conflict.details["conflicts"][0]["candidates"][0]["archived_records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|record| record["id"] == json!(reference.id))
    );
    archived_request.reference_choices.insert(
        "paper".into(),
        ReferenceChoice::Reuse {
            id: reference.id,
            keep_incoming_pdfs: false,
        },
    );
    assert_eq!(
        ws.preview_import(archived_request.clone())
            .unwrap_err()
            .code,
        "REFERENCE_REVIEW_REQUIRED"
    );
    assert_eq!(ws.record(reference.id).unwrap(), archived);
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[{
        "action":"archive","id":reference.id,"expect_revision":archived.revision,"archived":false
    }]})).unwrap();
    let independently_restored = ws.record(reference.id).unwrap();
    let plan = ws.preview_import(archived_request.clone()).unwrap();
    ws.apply_import(
        Uuid::new_v4(),
        archived_request,
        plan["plan"].as_str().unwrap().into(),
    )
    .unwrap();
    assert_eq!(ws.record(reference.id).unwrap(), independently_restored);

    let citation = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(first_target),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|record| {
            record.fields["relation_type"] == "reference_link"
                && record.fields["to_id"] == json!(reference.id)
        })
        .unwrap();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{
            "action":"archive","id":citation.id,"expect_revision":citation.revision,"archived":true
        }]}),
    )
    .unwrap();
    let fifth_task = create_task(first_target, true);
    let archived_link_source = temp.path().join("复用已归档文献关联");
    task_paper_package(
        &archived_link_source,
        fifth_task.payload.workspace_id,
        fifth_task.payload.task_id,
        first_target,
        "论文",
        pdf,
    );
    let archived_link_request = request(json!({"path":archived_link_source}));
    let conflict = ws
        .preview_import(archived_link_request.clone())
        .unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_LINK_ARCHIVED");
    assert_eq!(conflict.details["id"], json!(citation.id));
    let archived_citation = ws.record(citation.id).unwrap();
    assert!(archived_citation.archived_at.is_some());
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[{
        "action":"archive","id":citation.id,"expect_revision":archived_citation.revision,"archived":false
    }]})).unwrap();
    let plan = ws.preview_import(archived_link_request.clone()).unwrap();
    ws.apply_import(
        Uuid::new_v4(),
        archived_link_request,
        plan["plan"].as_str().unwrap().into(),
    )
    .unwrap();
    assert!(ws.record(citation.id).unwrap().archived_at.is_none());
}

#[test]
fn authorizes_topic_returns_after_restart_and_rejects_a_different_destination() {
    let temporary = tempfile::tempdir().unwrap();
    let root_a = temporary.path().join("原工作区");
    let workspace = Workspace::create(&root_a, "科研").unwrap();
    let workspace_id = workspace.info().unwrap().workspace_id;
    let allowed = Uuid::new_v4();
    let other = Uuid::new_v4();
    direction(&workspace, allowed, "允许的方向");
    direction(&workspace, other, "另外的方向");
    let task: TaskOptions = serde_json::from_value(json!({
        "target_id": allowed, "create_topics": true, "topic_limit": 3
    }))
    .unwrap();
    let task = workspace.register_task(Uuid::new_v4(), task).unwrap();
    let exported = temporary.path().join("原任务.zip");
    workspace
        .export_task(task.payload.task_id, &exported)
        .unwrap();
    assert!(exported.is_file());
    std::fs::remove_file(exported).unwrap();
    drop(workspace);

    let workspace = Workspace::open(&root_a).unwrap();
    let path = temporary.path().join("合法结果");
    result_package(
        &path,
        workspace_id,
        task.payload.task_id,
        allowed,
        allowed,
        "第一次回写",
    );
    let import = request(json!({"path": path}));
    let preview = workspace.preview_import(import.clone()).unwrap();
    assert_eq!(preview["report"]["intent"], "task-return");
    let operation = Uuid::new_v4();
    let plan = preview["plan"].as_str().unwrap().to_owned();
    let first_result = workspace
        .apply_import(operation, import.clone(), plan.clone())
        .unwrap();
    assert_eq!(
        workspace
            .research_task(task.payload.task_id)
            .unwrap()
            .returns,
        vec![operation]
    );
    let details = workspace.import_history_details(operation, 0).unwrap();
    assert_eq!(details["receipt"]["task_id"], json!(task.payload.task_id));
    assert_eq!(details["receipt"]["operation_id"], json!(operation));
    assert_eq!(details["receipt"]["intent"], "task-return");
    assert_eq!(details["items"], first_result["data"]["report"]["records"]);

    let workspace_b = Workspace::create(temporary.path().join("独立工作区"), "调研副本").unwrap();
    direction(&workspace_b, allowed, "映射到另一区");
    assert_eq!(
        workspace_b.preview_import(import).unwrap_err().code,
        "WORKSPACE_MISMATCH"
    );
    let unmapped = request(json!({"path":path,"intent":"portable-create"}));
    assert_eq!(
        workspace_b.preview_import(unmapped).unwrap_err().code,
        "TARGET_MAPPING_REQUIRED"
    );
    assert_eq!(workspace_b.info().unwrap().topic_count, 0);
    let mut mapping = serde_json::Map::new();
    mapping.insert(allowed.to_string(), json!(allowed));
    let portable =
        request(json!({"path":path, "intent":"portable-create", "external_map":mapping}));
    let preview = workspace_b.preview_import(portable.clone()).unwrap();
    assert_eq!(
        workspace_b
            .apply_import(Uuid::new_v4(), portable.clone(), plan.clone())
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    let portable_operation = Uuid::new_v4();
    let portable_plan = preview["plan"].as_str().unwrap().to_owned();
    let portable_result = workspace_b
        .apply_import(portable_operation, portable.clone(), portable_plan.clone())
        .unwrap();
    assert_eq!(
        workspace_b
            .apply_import(portable_operation, portable, portable_plan)
            .unwrap(),
        portable_result
    );
    assert_eq!(workspace_b.info().unwrap().topic_count, 1);

    let later = temporary.path().join("继续回写");
    result_package(
        &later,
        workspace_id,
        task.payload.task_id,
        allowed,
        allowed,
        "第二次回写",
    );
    let later_import = request(json!({"path":later}));
    let later_preview = workspace.preview_import(later_import.clone()).unwrap();
    let later_operation = Uuid::new_v4();
    workspace
        .apply_import(
            later_operation,
            later_import,
            later_preview["plan"].as_str().unwrap().into(),
        )
        .unwrap();
    assert!(
        workspace
            .research_task(task.payload.task_id)
            .unwrap()
            .returns
            .contains(&later_operation)
    );

    let unknown_task = temporary.path().join("未登记任务");
    result_package(
        &unknown_task,
        workspace_id,
        Uuid::new_v4(),
        allowed,
        allowed,
        "无授权回写",
    );
    assert_eq!(
        workspace
            .preview_import(request(json!({"path":unknown_task})))
            .unwrap_err()
            .code,
        "TASK_NOT_FOUND"
    );
    let tampered = temporary.path().join("修改过任务副本");
    result_package(
        &tampered,
        workspace_id,
        task.payload.task_id,
        allowed,
        allowed,
        "不能由副本授权",
    );
    let mut copied_task = serde_json::to_value(task.payload.clone()).unwrap();
    copied_task["scope"]["topic_limit"] = json!(500);
    std::fs::write(
        tampered.join("task.json"),
        serde_json::to_vec(&copied_task).unwrap(),
    )
    .unwrap();
    assert_eq!(
        workspace
            .preview_import(request(json!({"path":tampered})))
            .unwrap_err()
            .code,
        "TASK_MISMATCH"
    );

    let path = temporary.path().join("越界结果");
    result_package(
        &path,
        workspace_id,
        task.payload.task_id,
        allowed,
        other,
        "不得出现在其他方向",
    );
    let records = std::fs::read(path.join("records.json")).unwrap();
    let mut payload: Value = serde_json::from_slice(&records).unwrap();
    payload["records"][0]["fields"]["direction"] = json!({"id":other});
    // Keep this record reachable from the authorized root by providing another declared root.
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(path.join("manifest.json")).unwrap()).unwrap();
    manifest["roots"] = json!([{"local":"candidate"}]);
    manifest["package_type"] = json!("topic");
    std::fs::write(
        path.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::write(
        path.join("records.json"),
        serde_json::to_vec(&payload).unwrap(),
    )
    .unwrap();
    let illegal = workspace
        .preview_import(request(json!({"path":path})))
        .unwrap_err();
    assert_eq!(illegal.code, "TASK_SCOPE_VIOLATION");
    assert_eq!(workspace.info().unwrap().topic_count, 2);

    let after_close = temporary.path().join("关闭后结果");
    result_package(
        &after_close,
        workspace_id,
        task.payload.task_id,
        allowed,
        allowed,
        "已经关闭",
    );
    let stale_request = request(json!({"path": after_close}));
    let stale = workspace.preview_import(stale_request.clone()).unwrap();
    workspace.close_task(task.payload.task_id, false).unwrap();
    assert_eq!(
        workspace
            .apply_import(
                Uuid::new_v4(),
                stale_request,
                stale["plan"].as_str().unwrap().to_owned()
            )
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    assert_eq!(
        workspace
            .preview_import(request(json!({"path": after_close})))
            .unwrap_err()
            .code,
        "TASK_CLOSED"
    );
    let replay = workspace
        .apply_import(
            operation,
            request(json!({"path":temporary.path().join("合法结果")})),
            plan,
        )
        .unwrap();
    assert_eq!(replay, first_result);
    assert_eq!(workspace.info().unwrap().topic_count, 2);

    let cancelled_task = workspace
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({
                "target_id":allowed,"create_topics":true,
            }))
            .unwrap(),
        )
        .unwrap();
    let cancelled_id = cancelled_task.payload.task_id;
    let cancelled = temporary.path().join("已取消任务结果");
    result_package(
        &cancelled,
        workspace_id,
        cancelled_id,
        allowed,
        allowed,
        "已取消时不得写入",
    );
    workspace.close_task(cancelled_id, true).unwrap();
    assert_import_rejected(
        &workspace,
        request(json!({"path":cancelled})),
        "TASK_CLOSED",
    );
    assert!(
        workspace
            .research_task(cancelled_id)
            .unwrap()
            .returns
            .is_empty()
    );
    assert_eq!(workspace.info().unwrap().topic_count, 2);
}

#[test]
fn purging_a_returned_topic_does_not_reset_the_task_topic_limit() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "任务限额").unwrap();
    let direction_id = Uuid::new_v4();
    direction(&workspace, direction_id, "任务方向");
    let task = workspace
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({
                "target_id":direction_id,"create_topics":true,"topic_limit":1
            }))
            .unwrap(),
        )
        .unwrap();
    let first = temp.path().join("first");
    result_package(
        &first,
        workspace.info().unwrap().workspace_id,
        task.payload.task_id,
        direction_id,
        direction_id,
        "第一次回写",
    );
    let options = request(json!({"path":first}));
    let preview = workspace.preview_import(options.clone()).unwrap();
    workspace
        .apply_import(
            Uuid::new_v4(),
            options,
            preview["plan"].as_str().unwrap().into(),
        )
        .unwrap();
    let topic = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Topic),
            scope_id: Some(direction_id),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let mutation =
        json!({"action":"delete","id":topic.id,"expect_revision":topic.revision,"confirmed":true});
    let revision = workspace
        .preview_batch(json!({"operations":[mutation]}))
        .unwrap()["workspace_revision"]
        .clone();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"expect_workspace_revision":revision,"operations":[mutation]}),
        )
        .unwrap();
    let batch = workspace.record(topic.id).unwrap().delete_batch_id.unwrap();
    let plan = serde_json::to_value(workspace.preview_trash_purge(batch).unwrap()).unwrap();
    assert_eq!(plan["blockers"], json!([]));
    workspace
        .apply_trash_purge(
            Uuid::new_v4(),
            batch,
            plan["workspace_revision"].as_i64().unwrap(),
            "永久清理",
        )
        .unwrap();
    let second = temp.path().join("second");
    result_package(
        &second,
        workspace.info().unwrap().workspace_id,
        task.payload.task_id,
        direction_id,
        direction_id,
        "超限回写",
    );
    assert_eq!(
        workspace
            .preview_import(request(json!({"path":second})))
            .unwrap_err()
            .code,
        "TASK_SCOPE_VIOLATION"
    );
}

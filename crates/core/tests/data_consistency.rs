use research_core::{
    AttachmentAdd, ExportFormat, ExportRequest, ExportScope, ImportRequest, Kind, PackageLimits,
    RecordQuery, RepairOptions, Template, Workspace,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;
mod common;

fn write_package(
    path: &Path,
    package_type: &str,
    source: Option<Uuid>,
    roots: Value,
    records: Value,
) {
    fs::create_dir_all(path).unwrap();
    let manifest = json!({"format":"research-topic-package","schema_version":"1.0","package_id":Uuid::new_v4(),
        "package_type":package_type,"title":"数据一致性夹具","created_at":"2026-11-26T00:00:00Z","source":{"kind":"ai"},
        "source_workspace_id":source,"roots":roots,"target_hint":null,"records_file":"records.json","omitted":[]});
    fs::write(
        path.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    fs::write(
        path.join("records.json"),
        serde_json::to_vec(&json!({"records":records})).unwrap(),
    )
    .unwrap();
}
fn options(path: &Path) -> ImportRequest {
    serde_json::from_value(json!({"path":path})).unwrap()
}
fn commit(ws: &Workspace, request: ImportRequest) -> Value {
    let preview = ws.preview_import(request.clone()).unwrap();
    ws.apply_import(
        Uuid::new_v4(),
        request,
        preview["plan"].as_str().unwrap().into(),
    )
    .unwrap()
}

#[test]
fn category_creates_preserve_multiple_roots_and_do_not_generate_content() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("目录工作区"), "目录验收").unwrap();
    let directory_template = ws
        .templates()
        .unwrap()
        .into_iter()
        .find(|template| template.title == "目录结构")
        .unwrap();
    // Simulate a workspace created before the directory template was added.
    rusqlite::Connection::open(ws.root().join("data/workspace.sqlite"))
        .unwrap()
        .execute(
            "DELETE FROM template_versions WHERE id=?1",
            [directory_template.id.to_string()],
        )
        .unwrap();
    let source = temp.path().join("分类交换包");
    write_package(
        &source,
        "selection",
        None,
        json!([{"local":"a"},{"local":"b"}]),
        json!([
            {"record_key":"a","kind":"category","op":"create","fields":{"title":"根分类甲","role":"branch"}},
            {"record_key":"b","kind":"category","op":"create","fields":{"title":"根分类乙","role":"branch"}},
            {"record_key":"nested","kind":"category","op":"create","fields":{"title":"下级分类","role":"branch","parent":{"local":"a"}}},
            {"record_key":"direction","kind":"category","op":"create","fields":{"title":"研究方向","role":"direction","parent":{"local":"nested"}}}
        ]),
    );
    let mut request = options(&source);
    request.mount_at_root = true;
    let preview = ws.preview_import(request.clone()).unwrap();
    assert_eq!(preview["report"]["records"].as_array().unwrap().len(), 4);
    let changes = preview["report"]["additional_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 4);
    assert!(changes.iter().all(|change| change["kind"] == "category"));
    assert_eq!(ws.info().unwrap().category_count, 0);
    assert!(
        ws.templates()
            .unwrap()
            .iter()
            .all(|template| template.id != directory_template.id)
    );
    commit(&ws, request);
    assert!(
        ws.templates()
            .unwrap()
            .iter()
            .any(|template| template.id == directory_template.id)
    );
    let tree = ws.tree(Default::default()).unwrap();
    assert_eq!(
        tree.iter()
            .filter(|entry| entry.record.scope_id.is_none())
            .count(),
        2
    );
    let direction = tree
        .iter()
        .find(|entry| entry.record.fields["role"] == "direction")
        .unwrap();
    let parent = tree
        .iter()
        .find(|entry| Some(entry.record.id) == direction.record.scope_id)
        .unwrap();
    assert_eq!(parent.record.title(), "下级分类");
    assert_eq!(
        ws.content_progress(direction.record.id).unwrap()["tracked"],
        0
    );
    assert!(
        ws.list_records(RecordQuery {
            kind: Some(Kind::Section),
            ..Default::default()
        })
        .unwrap()
        .items
        .is_empty()
    );
    assert!(
        fs::read_dir(ws.root().join("content"))
            .unwrap()
            .next()
            .is_none()
    );
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn import_rejects_an_orphan_reference_relation_without_writing_any_records() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("科研"), "拒绝孤儿关联").unwrap();
    let package = temp.path().join("缺少关联端点的包");
    write_package(
        &package,
        "direction",
        None,
        json!([{"local":"direction"}]),
        json!([
            {"record_key":"direction","kind":"category","op":"create","fields":{"role":"direction","title":"合成方向"}},
            {"record_key":"link","kind":"relation","op":"create","fields":{"relation_type":"reference_link",
              "from":{"local":"direction"},"from_type":"category","to":{"local":"missing_reference"},"to_type":"reference"}}
        ]),
    );
    let original = ws.info().unwrap();
    let original_records = ws.list_records(RecordQuery::default()).unwrap().items;
    let outside = temp.path().join("工作区外原文件.txt");
    fs::write(&outside, "工作区外的合成校验文件").unwrap();
    assert_eq!(
        ws.preview_import(options(&package)).unwrap_err().code,
        "INVALID_PACKAGE"
    );
    assert_eq!(ws.info().unwrap(), original);
    assert_eq!(
        ws.list_records(RecordQuery::default()).unwrap().items,
        original_records
    );
    assert_eq!(
        fs::read_to_string(outside).unwrap(),
        "工作区外的合成校验文件"
    );
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn selecting_directions_in_a_field_can_resume_without_duplicating_the_ancestor_or_reference() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("接收区"), "领域分批验收").unwrap();
    let source = temp.path().join("三方向领域包");
    let mut rows = vec![
        json!({"record_key":"field","op":"create","kind":"category","fields":{"role":"branch","title":"合成领域"}}),
        json!({"record_key":"shared","op":"create","kind":"reference","fields":{"type":"article","title":"合成共享文献","doi":"10.0000/field.shared","verification_status":"verified"}}),
    ];
    for index in 1..=3 {
        let direction = format!("direction_{index}");
        rows.push(json!({"record_key":direction,"op":"create","kind":"category","fields":{"role":"direction","title":format!("方向 {index}"),"parent":{"local":"field"}}}));
        rows.push(json!({"record_key":format!("link_{index}"),"op":"create","kind":"relation","fields":{"relation_type":"reference_link","from":{"local":direction},"from_type":"category","to":{"local":"shared"},"to_type":"reference"}}));
    }
    write_package(
        &source,
        "field",
        None,
        json!([{"local":"field"}]),
        json!(rows),
    );
    let first: ImportRequest =
        serde_json::from_value(json!({"path":source,"selected_roots":["direction_1"]})).unwrap();
    let second: ImportRequest =
        serde_json::from_value(json!({"path":source,"selected_roots":["direction_2"]})).unwrap();
    assert_eq!(commit(&ws, first.clone())["changed"], true);
    assert_eq!(ws.info().unwrap().category_count, 2);
    assert_eq!(ws.info().unwrap().reference_count, 1);
    assert_eq!(commit(&ws, second)["changed"], true);
    assert_eq!(ws.info().unwrap().category_count, 3);
    assert_eq!(ws.info().unwrap().reference_count, 1);
    assert_eq!(commit(&ws, first.clone())["changed"], false);
    let records = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(records.items[0].fields["verification_status"], "unverified");
    let mut header: Value =
        serde_json::from_slice(&fs::read(source.join("manifest.json")).unwrap()).unwrap();
    header["title"] = json!("同包 ID 修改后不再复用");
    fs::write(
        source.join("manifest.json"),
        serde_json::to_vec(&header).unwrap(),
    )
    .unwrap();
    assert_eq!(
        ws.preview_import(first).unwrap_err().code,
        "PACKAGE_ID_REUSED"
    );
    assert!(ws.doctor().unwrap().healthy);
}
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/v0.1.4/examples/方向快照往返示例")
}

#[test]
fn a_topic_can_be_imported_and_an_incremental_section_update_respects_its_baseline() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("科研区"), "增量验收").unwrap();
    let direction = Uuid::new_v4();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"create","kind":"category","id":direction,
        "fields":{"role":"direction","title":"目标方向"}}]}),
    )
    .unwrap();
    let topic_id = Uuid::new_v4();
    let topic = temp.path().join("单选题新增");
    write_package(
        &topic,
        "topic",
        None,
        json!([{"local":"topic"}]),
        json!([
            {"record_key":"topic","id":topic_id,"kind":"topic","op":"create","fields":{"title":"新选题","summary":"可复核的选题简介","decision_status":"prioritized"}}
        ]),
    );
    commit(
        &ws,
        serde_json::from_value(json!({"path":topic,"target_parent_id":direction})).unwrap(),
    );
    let list = || {
        ws.list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic_id),
            ..Default::default()
        })
        .unwrap()
        .items
    };
    let notes = list()
        .into_iter()
        .find(|item| item.fields["key"] == "personal_notes")
        .unwrap();
    let evaluation = Uuid::new_v4();
    let template_id = Uuid::new_v4();
    let reference = Uuid::new_v4();
    let reference_link = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":notes.id,"expect_revision":notes.revision,"expect_body_hash":notes.body_hash,
         "body":"独立的个人笔记（合成）"},
        {"action":"create","kind":"reference","id":reference,"fields":{"title":"选题参考文献","type":"article"}},
        {"action":"create","kind":"relation","id":reference_link,"fields":{"relation_type":"reference_link",
         "from_id":topic_id,"from_type":"topic","to_id":reference,"to_type":"reference"}},
        {"action":"create","id":evaluation,"kind":"evaluation","fields":{"owner_id":topic_id,"owner_type":"topic",
         "template_snapshot":{"title":"选题评价","version":1,"template_id":template_id,"dimensions":[
             {"key":"benefit","title":"收益","min":0,"max":10,"weight":1,"direction":"higher_better","anchors":{}}
         ]},"scores":[{"dimension_key":"benefit","value":7}]}}
    ]})).unwrap();
    ws.select_evaluation(
        Uuid::new_v4(),
        topic_id,
        ws.record(topic_id).unwrap().revision,
        Some(evaluation),
    )
    .unwrap();
    let asset_bytes = b"synthetic topic attachment";
    let asset = temp.path().join("选题附件.txt");
    fs::write(&asset, asset_bytes).unwrap();
    ws.add_attachments(
        Uuid::new_v4(),
        AttachmentAdd {
            paths: vec![asset],
            owner_id: Some(topic_id),
            expect_revision: Some(ws.record(topic_id).unwrap().revision),
            folder_id: None,
        },
    )
    .unwrap();
    let attachments = || {
        ws.list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
    };
    let relations = || {
        ws.list_records(RecordQuery {
            kind: Some(Kind::Relation),
            ..Default::default()
        })
        .unwrap()
        .items
    };
    let original_attachments = attachments();
    let original_relations = relations();
    assert_eq!(original_attachments.len(), 1);
    assert_eq!(original_relations.len(), 2);
    let asset_info = ws.attachment_info(original_attachments[0].id).unwrap();
    assert_eq!(asset_info.availability, "available");
    let original_evaluation = ws.record(evaluation).unwrap();
    let frontier = list()
        .into_iter()
        .find(|item| item.fields["key"] == "frontier")
        .unwrap();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"update","id":frontier.id,
        "expect_revision":frontier.revision,"expect_body_hash":frontier.body_hash,"body":""}]}),
    )
    .unwrap();
    let frontier = ws.record(frontier.id).unwrap();
    let before = list();
    let write_update = |name, revision, base| {
        let path = temp.path().join(name);
        write_package(
            &path,
            "update",
            Some(ws.info().unwrap().workspace_id),
            json!([{"local":"frontier"}]),
            json!([
                {"record_key":"frontier","kind":"section","id":frontier.id,"op":"update","expect_revision":revision,
                 "expect_body_hash":base,"fields":{"body_file":"frontier.md"}}
            ]),
        );
        fs::write(path.join("frontier.md"), "新前沿正文（合成）").unwrap();
        options(&path)
    };
    let original = write_update("过期的更新", frontier.revision, frontier.body_hash.clone());
    let original_plan = ws.preview_import(original.clone()).unwrap()["plan"]
        .as_str()
        .unwrap()
        .to_owned();
    let disk = ws.root().join(frontier.body_path.as_deref().unwrap());
    fs::write(&disk, "磁盘版本变化，数据库尚未登记").unwrap();
    let error = ws
        .apply_import(Uuid::new_v4(), original.clone(), original_plan)
        .unwrap_err();
    assert!(matches!(error.code, "BODY_CONFLICT" | "PLAN_STALE"));
    assert_eq!(
        fs::read_to_string(&disk).unwrap(),
        "磁盘版本变化，数据库尚未登记"
    );
    fs::write(disk, "").unwrap();
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"update","id":frontier.id,"expect_revision":frontier.revision,
        "expect_body_hash":frontier.body_hash,"body":"本地编辑版本"}]})).unwrap();
    assert_eq!(
        ws.preview_import(original).unwrap_err().code,
        "REVISION_CONFLICT"
    );
    let newest = ws.record(frontier.id).unwrap();
    commit(
        &ws,
        write_update("采用新基线", newest.revision, newest.body_hash),
    );
    assert_eq!(
        ws.markdown(frontier.id).unwrap().body.as_deref(),
        Some("新前沿正文（合成）")
    );
    let after = list();
    assert_eq!(before.len(), 15);
    for item in before.iter().filter(|item| item.id != frontier.id) {
        assert_eq!(after.iter().find(|record| record.id == item.id), Some(item));
    }
    assert_eq!(
        ws.markdown(notes.id).unwrap().body.as_deref(),
        Some("独立的个人笔记（合成）")
    );
    assert_eq!(
        ws.record(topic_id).unwrap().fields["current_evaluation_id"],
        json!(evaluation)
    );
    assert_eq!(ws.record(evaluation).unwrap(), original_evaluation);
    assert_eq!(ws.evaluation_score(evaluation).unwrap().score, Some(7.0));
    assert_eq!(attachments(), original_attachments);
    assert_eq!(relations(), original_relations);
    assert_eq!(
        ws.attachment_info(original_attachments[0].id).unwrap(),
        asset_info
    );
    assert_eq!(
        fs::read(ws.root().join(asset_info.relative_path)).unwrap(),
        asset_bytes
    );
    let reopened = Workspace::open(ws.root()).unwrap();
    let topic = reopened.record(topic_id).unwrap();
    assert_eq!(topic.fields["summary"], "可复核的选题简介");
    assert_eq!(topic.fields["decision_status"], "prioritized");
    assert_eq!(
        reopened.record(reference_link).unwrap().scope_id,
        Some(topic_id)
    );
    assert_eq!(
        reopened.record(reference_link).unwrap().fields["to_id"],
        json!(reference)
    );
    assert_eq!(reopened.record(reference).unwrap().title(), "选题参考文献");
    assert_eq!(
        reopened.evaluation_score(evaluation).unwrap().score,
        Some(7.0)
    );
    assert_eq!(
        reopened
            .attachment_info(original_attachments[0].id)
            .unwrap()
            .availability,
        "available"
    );
    assert!(reopened.doctor().unwrap().healthy);
}

#[test]
fn single_section_and_cross_category_selection_export_only_the_scope_and_required_dependencies() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("选择源"), "局部导出").unwrap();
    let first_branch = Uuid::new_v4();
    let second_branch = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let second_direction = Uuid::new_v4();
    let unselected_direction = Uuid::new_v4();
    let topic = Uuid::new_v4();
    let reference = Uuid::new_v4();
    let relation = Uuid::new_v4();
    source.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":first_branch,"fields":{"title":"领域一","role":"branch"}},
        {"action":"create","kind":"category","id":second_branch,"fields":{"title":"领域二","role":"branch"}},
        {"action":"create","kind":"category","id":direction,"fields":{"title":"被选板块方向","role":"direction","parent_id":first_branch}},
        {"action":"create","kind":"category","id":second_direction,"fields":{"title":"另一个选中方向","role":"direction","parent_id":second_branch}},
        {"action":"create","kind":"category","id":unselected_direction,"fields":{"title":"未选方向","role":"direction","parent_id":second_branch}},
        {"action":"create","kind":"topic","id":topic,"fields":{"title":"板块所属选题","direction_id":direction}},
        {"action":"create","kind":"reference","id":reference,"fields":{"title":"局部包文献依赖","type":"article"}}
    ]})).unwrap();
    let section = source
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["key"] == "frontier")
        .unwrap();
    source.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":section.id,"expect_revision":section.revision,"expect_body_hash":section.body_hash,"body":"选中板块的唯一合成正文"},
        {"action":"create","kind":"relation","id":relation,"fields":{"from_id":section.id,"from_type":"section",
          "to_id":reference,"to_type":"reference","relation_type":"reference_link"}}
    ]})).unwrap();
    let expected = [
        (
            "方向包",
            vec![direction],
            "direction",
            vec![direction, topic, section.id, relation, reference],
            vec![first_branch, second_direction],
        ),
        (
            "选题包",
            vec![topic],
            "topic",
            vec![
                first_branch,
                direction,
                topic,
                section.id,
                relation,
                reference,
            ],
            vec![second_direction],
        ),
        (
            "板块包",
            vec![section.id],
            "selection",
            vec![
                first_branch,
                direction,
                topic,
                section.id,
                relation,
                reference,
            ],
            vec![second_direction],
        ),
        (
            "跨分类包",
            vec![section.id, second_direction],
            "selection",
            vec![
                first_branch,
                direction,
                topic,
                section.id,
                relation,
                reference,
                second_direction,
            ],
            vec![unselected_direction],
        ),
        (
            "领域包",
            vec![first_branch],
            "field",
            vec![
                first_branch,
                direction,
                topic,
                section.id,
                relation,
                reference,
            ],
            vec![second_branch, second_direction],
        ),
    ];
    for (name, roots, package_type, included, omitted) in expected {
        let path = temporary.path().join(name);
        source
            .export_data(ExportRequest {
                path: path.clone(),
                format: ExportFormat::Directory,
                scope: ExportScope {
                    roots,
                    ..Default::default()
                },
                limits: Default::default(),
            })
            .unwrap();
        let manifest: Value =
            serde_json::from_slice(&fs::read(path.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["package_type"], package_type);
        let records: Value =
            serde_json::from_slice(&fs::read(path.join("records.json")).unwrap()).unwrap();
        let rows = records["records"].as_array().unwrap();
        for id in included {
            assert!(
                rows.iter().any(|row| row["id"] == json!(id)),
                "{name} 缺少 {id}"
            );
        }
        for id in omitted {
            assert!(
                !rows.iter().any(|row| row["id"] == json!(id)),
                "{name} 额外包含 {id}"
            );
        }
        if name == "板块包" {
            let topic_sections = rows
                .iter()
                .filter(|row| {
                    row["kind"] == "section" && row["fields"]["owner"]["id"] == json!(topic)
                })
                .collect::<Vec<_>>();
            assert_eq!(topic_sections.len(), 1);
            assert_eq!(topic_sections[0]["id"], json!(section.id));
        }
        let target = Workspace::create(temporary.path().join(format!("接收{name}")), name).unwrap();
        commit(&target, options(&path));
        assert_eq!(
            target.markdown(section.id).unwrap().body.as_deref(),
            Some("选中板块的唯一合成正文")
        );
        assert_eq!(
            target.record(relation).unwrap().fields["to_id"],
            json!(reference)
        );
        assert!(target.doctor().unwrap().healthy);
    }
}

#[test]
fn even_unselected_update_records_reject_a_different_workspace() {
    let root = tempfile::tempdir().unwrap();
    let origin = Workspace::create(root.path().join("来源"), "同源快照").unwrap();
    let not_this_space = origin.info().unwrap().workspace_id;
    let ws = Workspace::create(root.path().join("目标"), "科研").unwrap();
    let parent = Uuid::new_v4();
    origin.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":parent,"fields":{"role":"direction","title":"已有方向","content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}}
    ]})).unwrap();
    let section = origin
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(parent),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|section| section.fields["key"] == "overview")
        .unwrap();
    let export_snapshot = |path: &Path| {
        origin
            .export_data(ExportRequest {
                path: path.to_owned(),
                format: ExportFormat::Zip,
                scope: ExportScope {
                    roots: vec![parent],
                    personal: true,
                    ..Default::default()
                },
                limits: PackageLimits::default(),
            })
            .unwrap()
    };
    let identical = root.path().join("相同基线快照.zip");
    export_snapshot(&identical);
    commit(
        &ws,
        serde_json::from_value(json!({"path":identical,"adopt_content_template":true})).unwrap(),
    );
    let copied = ws.record(section.id).unwrap();
    assert_eq!(copied.revision, section.revision);
    assert_eq!(copied.body_hash, section.body_hash);
    let revision = ws.record(parent).unwrap().revision;
    for package_type in ["direction", "field", "topic", "selection", "update"] {
        let package = root.path().join(package_type);
        write_package(
            &package,
            package_type,
            Some(not_this_space),
            json!([{"local":"change"}]),
            json!([
                {"record_key":"change","kind":"section","id":section.id,"op":"update","expect_revision":section.revision,
                 "expect_body_hash":section.body_hash,"fields":{"body_file":"new.md"}}
            ]),
        );
        fs::write(package.join("new.md"), "合法来源的新正文").unwrap();
        let request: ImportRequest =
            serde_json::from_value(json!({"path":package,"selected_roots":[]})).unwrap();
        assert_eq!(
            ws.preview_import(request.clone()).unwrap_err().code,
            "WORKSPACE_MISMATCH"
        );
        assert_eq!(
            ws.apply_import(Uuid::new_v4(), request, "old-plan".into())
                .unwrap_err()
                .code,
            "WORKSPACE_MISMATCH"
        );
    }
    let without_source = root.path().join("未声明来源");
    write_package(
        &without_source,
        "update",
        None,
        json!([{"local":"update"}]),
        json!([
            {"record_key":"update","kind":"section","id":section.id,"op":"update","expect_revision":section.revision,
             "expect_body_hash":section.body_hash,"fields":{"body_file":"new.md"}}
        ]),
    );
    fs::write(without_source.join("new.md"), "来源不明的正文").unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(without_source.join("manifest.json")).unwrap()).unwrap();
    manifest["target_hint"] = json!({"workspace_id":ws.info().unwrap().workspace_id});
    fs::write(
        without_source.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    assert_eq!(
        ws.preview_import(options(&without_source))
            .unwrap_err()
            .code,
        "INVALID_PACKAGE"
    );
    assert_eq!(ws.record(parent).unwrap().revision, revision);
    assert_eq!(ws.record(section.id).unwrap(), copied);
    let update = root.path().join("update");
    commit(&origin, options(&update));
    assert_eq!(
        origin.markdown(section.id).unwrap().body.as_deref(),
        Some("合法来源的新正文")
    );
    let changed = root.path().join("可显式更新的快照.zip");
    export_snapshot(&changed);
    let reviewed = ws.preview_import(options(&changed)).unwrap();
    let mut merge: ImportRequest =
        serde_json::from_value(json!({"path":changed,"snapshot_fields":{
            (format!("record_{}",section.id)):["body"]
        }}))
        .unwrap();
    merge.reviewed_snapshot_revision = reviewed["workspace_revision"].as_i64();
    let local = ws.markdown(section.id).unwrap().body;
    let change_workspace = || {
        ws.apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"create","kind":"resource","id":Uuid::new_v4(),
                "fields":{"title":format!("并发修改 {}", Uuid::new_v4()),"type":"dataset"}
            }]}),
        )
        .unwrap();
    };
    change_workspace();
    assert_eq!(
        ws.preview_import(merge.clone()).unwrap_err().code,
        "PLAN_STALE"
    );
    assert_eq!(ws.markdown(section.id).unwrap().body, local);
    merge.reviewed_snapshot_revision = Some(ws.info().unwrap().workspace_revision);
    let plan = ws.preview_import(merge.clone()).unwrap()["plan"]
        .as_str()
        .unwrap()
        .to_owned();
    change_workspace();
    assert_eq!(
        ws.apply_import(Uuid::new_v4(), merge.clone(), plan)
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    assert_eq!(ws.markdown(section.id).unwrap().body, local);
    merge.reviewed_snapshot_revision = Some(ws.info().unwrap().workspace_revision);
    commit(&ws, merge);
    assert_eq!(
        ws.markdown(section.id).unwrap().body.as_deref(),
        Some("合法来源的新正文")
    );
}

#[test]
fn an_explicit_null_baseline_is_required_for_the_first_resource_body() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspace::create(root.path().join("科研"), "资源").unwrap();
    let id = Uuid::new_v4();
    let imported = Uuid::new_v4();
    let occupied_id = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"resource","id":id,"fields":{"title":"样例语料","type":"dataset"}},
        {"action":"create","kind":"resource","id":imported,"fields":{"title":"导入说明的资源","type":"software"}},
        {"action":"create","kind":"resource","id":occupied_id,"fields":{"title":"未登记位置已占用","type":"dataset"}}
    ]})).unwrap();
    let before = ws.record(id).unwrap();
    assert_eq!(ws.markdown(id).unwrap().state, "unregistered");
    let mut mutation =
        json!({"action":"update","id":id,"expect_revision":before.revision,"body":""});
    let error = ws
        .apply_batch(Uuid::new_v4(), json!({"operations":[mutation]}))
        .unwrap_err();
    assert_eq!(error.code, "INVALID_FIELD");
    mutation["expect_body_hash"] = Value::Null;
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[mutation]}))
        .unwrap();
    let empty = ws.markdown(id).unwrap();
    assert_eq!(empty.body.as_deref(), Some(""));
    assert_eq!(
        empty.actual_hash.as_deref(),
        Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
    );
    assert_eq!(
        ws.apply_batch(Uuid::new_v4(), json!({"operations":[mutation]}))
            .unwrap_err()
            .code,
        "REVISION_CONFLICT"
    );
    fs::remove_file(ws.root().join(empty.record.body_path.as_deref().unwrap())).unwrap();
    assert_eq!(ws.markdown(id).unwrap().state, "missing");
    let missing=ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"update","id":id,"expect_revision":empty.record.revision,"expect_body_hash":empty.record.body_hash,"body":"覆盖"}
    ]})).unwrap_err();
    assert_eq!(missing.code, "BODY_CONFLICT");

    let original = ws.record(imported).unwrap();
    let package = root.path().join("首次导入资源正文");
    write_package(
        &package,
        "update",
        Some(ws.info().unwrap().workspace_id),
        json!([{"local":"resource"}]),
        json!([
            {"record_key":"resource","kind":"resource","id":imported,"op":"update","expect_revision":original.revision,
             "expect_body_hash":null,"fields":{"body_file":"resource.md"}}
        ]),
    );
    fs::write(package.join("resource.md"), "通过数据包首次写入说明").unwrap();
    commit(&ws, options(&package));
    let current = ws.markdown(imported).unwrap();
    assert_eq!(current.body.as_deref(), Some("通过数据包首次写入说明"));
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"update","id":imported,
        "expect_revision":current.record.revision,"expect_body_hash":current.record.body_hash,"body":""}]})).unwrap();
    let cleared = ws.markdown(imported).unwrap();
    assert_eq!(cleared.body.as_deref(), Some(""));
    assert_eq!(cleared.actual_hash, empty.actual_hash);
    assert_eq!(cleared.record.body_path, current.record.body_path);

    let occupied_path = ws
        .root()
        .join(format!("content/resources/{occupied_id}/description.md"));
    fs::create_dir_all(occupied_path.parent().unwrap()).unwrap();
    fs::write(&occupied_path, "未由工作区登记的合成正文").unwrap();
    let original = ws.record(occupied_id).unwrap();
    let conflict = ws
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{"action":"update","id":occupied_id,
        "expect_revision":original.revision,"expect_body_hash":null,"body":"拒绝覆盖"}]}),
        )
        .unwrap_err();
    assert_eq!(conflict.code, "BODY_CONFLICT");
    assert_eq!(
        fs::read_to_string(&occupied_path).unwrap(),
        "未由工作区登记的合成正文"
    );
    assert_eq!(ws.record(occupied_id).unwrap(), original);

    let review = || {
        research_core::dispatch(&ws, "resource review-disk-body", json!({"id":occupied_id}))
            .unwrap()
    };
    let adopt = |review: &Value| {
        research_core::dispatch(
            &ws,
            "resource adopt-disk-body",
            json!({
                "id":occupied_id,"expect_revision":review["revision"],"sha256":review["sha256"]
            }),
        )
    };
    let first_review = review();
    assert_eq!(first_review["body"], "未由工作区登记的合成正文");
    let newer_text = "\u{feff}合成磁盘认领示例\r\n";
    fs::write(&occupied_path, newer_text).unwrap();
    assert_eq!(adopt(&first_review).unwrap_err().code, "BODY_CONFLICT");
    assert_eq!(ws.record(occupied_id).unwrap(), original);
    let second_review = review();
    let receipt = adopt(&second_review).unwrap();
    assert_eq!(fs::read(&occupied_path).unwrap(), newer_text.as_bytes());
    assert_eq!(
        ws.record(occupied_id).unwrap().body_hash,
        Some(second_review["sha256"].as_str().unwrap().into())
    );
    let matches =
        research_core::dispatch(&ws, "search query", json!({"query":"认领示例"})).unwrap();
    assert_eq!(matches["items"][0]["record"]["id"], json!(occupied_id));
    assert_eq!(adopt(&second_review).unwrap_err().code, "REVISION_CONFLICT");

    let operation = Uuid::parse_str(receipt["operation_id"].as_str().unwrap()).unwrap();
    let undo = ws.preview_undo(operation).unwrap();
    ws.apply_undo(
        Uuid::new_v4(),
        operation,
        undo["workspace_revision"].as_i64().unwrap(),
        true,
    )
    .unwrap();
    assert_eq!(ws.markdown(occupied_id).unwrap().state, "unregistered");
    assert_eq!(fs::read(occupied_path).unwrap(), newer_text.as_bytes());
}

fn asset_package(
    path: &Path,
    title: &str,
    id: Uuid,
    hash: &str,
    input: Option<&[u8]>,
    size: usize,
) {
    let manifest_root = json!([{"local":"dir"}]);
    let mut asset = json!({"display_name":format!("{title}数据"),"size_bytes":size,"sha256":hash});
    if input.is_some() {
        asset["asset_file"] = json!("assets/shared.txt");
    } else {
        asset["omitted"] = json!(true);
    }
    write_package(
        path,
        "direction",
        None,
        manifest_root,
        json!([
            {"record_key":"dir","op":"create","kind":"category","fields":{"title":title,"role":"direction"}},
            {"record_key":"attachment","op":"create","kind":"attachment","id":id,"fields":asset},
            {"record_key":"link","op":"create","kind":"relation","fields":{"relation_type":"attachment_link",
                "from":{"local":"dir"},"from_type":"category","to":{"local":"attachment"},"to_type":"attachment"}},
        ]),
    );
    if let Some(bytes) = input {
        fs::create_dir(path.join("assets")).unwrap();
        fs::write(path.join("assets/shared.txt"), bytes).unwrap();
    }
}

#[test]
fn a_shared_asset_fills_every_reference_and_omission_cannot_downgrade_it() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspace::create(root.path().join("科研"), "共享资产").unwrap();
    let bytes = b"synthetic asset";
    let hash = format!("{:x}", Sha256::digest(bytes));
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let third = Uuid::new_v4();
    let package_a = root.path().join("缺文件");
    asset_package(&package_a, "方向一", first, &hash, None, bytes.len());
    commit(&ws, options(&package_a));
    assert_eq!(ws.attachment_info(first).unwrap().availability, "pending");
    let invalid = root.path().join("错误字节");
    asset_package(
        &invalid,
        "错误附件方向",
        Uuid::new_v4(),
        &hash,
        Some(b"unverified body"),
        bytes.len(),
    );
    let check = ws.preview_import(options(&invalid)).unwrap_err();
    assert_eq!(check.code, "ASSET_HASH_MISMATCH");
    let wrong_size = root.path().join("声明大小错误");
    asset_package(
        &wrong_size,
        "错误大小方向",
        Uuid::new_v4(),
        &hash,
        Some(bytes),
        bytes.len() + 1,
    );
    assert_eq!(
        ws.preview_import(options(&wrong_size)).unwrap_err().code,
        "ASSET_HASH_MISMATCH"
    );
    assert_eq!(ws.attachment_info(first).unwrap().availability, "pending");
    let pending_backup = root.path().join("待补资料备份.zip");
    assert_eq!(ws.backup(&pending_backup).unwrap()["pending_assets"], 1);
    let pending_workspace =
        Workspace::restore_backup(&pending_backup, &root.path().join("待补资料恢复")).unwrap();
    assert_eq!(
        pending_workspace
            .attachment_info(first)
            .unwrap()
            .availability,
        "pending"
    );
    assert!(pending_workspace.doctor().unwrap().healthy);
    let package_b = root.path().join("带文件");
    asset_package(
        &package_b,
        "方向二",
        second,
        &hash,
        Some(bytes),
        bytes.len(),
    );
    commit(&ws, options(&package_b));
    let first_asset = ws.attachment_info(first).unwrap();
    assert_eq!(first_asset.availability, "available");
    assert_eq!(first_asset, ws.attachment_info(second).unwrap());
    for (id, name) in [(first, "方向一另存.txt"), (second, "方向二另存.txt")] {
        let output = root.path().join(name);
        assert_eq!(ws.export_attachment(id, &output).unwrap(), first_asset);
        assert_eq!(
            format!("{:x}", Sha256::digest(fs::read(output).unwrap())),
            hash
        );
    }
    let package_c = root.path().join("省略文件");
    asset_package(&package_c, "方向三", third, &hash, None, bytes.len());
    commit(&ws, options(&package_c));
    assert_eq!(first_asset, ws.attachment_info(third).unwrap());
    assert_eq!(
        fs::read(ws.root().join(&first_asset.relative_path)).unwrap(),
        bytes
    );
    fs::remove_file(ws.root().join(&first_asset.relative_path)).unwrap();
    assert_eq!(ws.attachment_info(second).unwrap().availability, "fault");
    assert!(
        ws.doctor()
            .unwrap()
            .issues
            .iter()
            .any(|issue| issue.code == "ASSET_FAULT")
    );
    assert_eq!(
        ws.backup(&root.path().join("故障备份.zip"))
            .unwrap_err()
            .code,
        "BACKUP_INCONSISTENT"
    );
    let package_d = root.path().join("故障后省略文件");
    let fourth = Uuid::new_v4();
    asset_package(&package_d, "方向四", fourth, &hash, None, bytes.len());
    commit(&ws, options(&package_d));
    assert_eq!(ws.attachment_info(fourth).unwrap().availability, "fault");
    let repaired_backup = root.path().join("资产修复备份.zip");
    let plan = ws
        .preview_repair(RepairOptions {
            capture: root.path().join("资产故障现场.zip"),
            backup: Some(repaired_backup.clone()),
            record_id: None,
            asset_sha256: Some(hash),
            source_file: Some(package_b.join("assets/shared.txt")),
        })
        .unwrap();
    assert_eq!(
        ws.apply_repair(plan, true).unwrap()["backup"]["status"],
        "complete"
    );
    let restored =
        Workspace::restore_backup(&repaired_backup, &root.path().join("已修复资料恢复")).unwrap();
    for id in [first, second, third, fourth] {
        assert_eq!(
            restored.attachment_info(id).unwrap().availability,
            "available"
        );
    }
    assert_eq!(
        fs::read(restored.root().join(&first_asset.relative_path)).unwrap(),
        bytes
    );
    let links = restored
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            ..Default::default()
        })
        .unwrap()
        .items;
    let link_to = |attachment| {
        links
            .iter()
            .find(|record| record.fields["to_id"] == json!(attachment))
            .unwrap()
    };
    let detached = link_to(first);
    let retained = link_to(second);
    let retained_asset = restored.attachment_info(second).unwrap();
    let mut unlink = json!({"operations":[{"action":"delete","id":detached.id,"expect_revision":detached.revision}]});
    let preview = restored.preview_batch(unlink.clone()).unwrap();
    unlink["expect_workspace_revision"] = preview["workspace_revision"].clone();
    unlink["operations"][0]["confirmed"] = json!(true);
    restored.apply_batch(Uuid::new_v4(), unlink).unwrap();
    let reopened = Workspace::open(restored.root()).unwrap();
    assert!(reopened.record(detached.id).unwrap().deleted_at.is_some());
    assert_eq!(reopened.record(retained.id).unwrap(), *retained);
    assert_eq!(reopened.attachment_info(second).unwrap(), retained_asset);
    let saved = root.path().join("解除其他关系后的另存.txt");
    reopened.export_attachment(second, &saved).unwrap();
    assert_eq!(fs::read(saved).unwrap(), bytes);
    assert!(reopened.doctor().unwrap().healthy);
}

#[test]
fn ordinary_create_reuses_an_existing_object_and_its_empty_section_without_overwrite() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspace::create(root.path().join("科研"), "保护已有数据").unwrap();
    let id = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":id,"fields":{"role":"direction","title":"原名称","summary":"保留旧简介","content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}}
    ]})).unwrap();
    let overview = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(id),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["key"] == "overview")
        .unwrap();
    let package = root.path().join("现有冲突");
    write_package(
        &package,
        "direction",
        None,
        json!([{"local":"dir"}]),
        json!([
            {"record_key":"dir","op":"create","kind":"category","id":id,"fields":{"role":"direction","title":"改名","summary":"外部简介"}},
            {"record_key":"overview","op":"create","kind":"section","fields":{"owner":{"local":"dir"},"owner_type":"category",
                "key":"overview","title":"外部板块标题","body_file":"content/overview.md"}}
        ]),
    );
    fs::create_dir(package.join("content")).unwrap();
    fs::write(package.join("content/overview.md"), "外部正文").unwrap();
    let forbidden: ImportRequest =
        serde_json::from_value(json!({"path":package,"snapshot_fields":{"overview":["body"]}}))
            .unwrap();
    assert_eq!(
        ws.preview_import(forbidden.clone()).unwrap_err().code,
        "INVALID_IMPORT_OPTIONS"
    );
    assert_eq!(
        ws.apply_import(Uuid::new_v4(), forbidden, "irrelevant".into())
            .unwrap_err()
            .code,
        "INVALID_IMPORT_OPTIONS"
    );
    let result = commit(&ws, options(&package));
    assert_eq!(result["changed"], false);
    assert_eq!(ws.record(id).unwrap().title(), "原名称");
    assert_eq!(ws.record(id).unwrap().fields["summary"], "保留旧简介");
    assert_eq!(ws.markdown(overview.id).unwrap().state, "unregistered");
    assert_eq!(ws.record(overview.id).unwrap().title(), "方向概述");
}

#[test]
fn portable_task_creates_keep_verified_shared_metadata_and_prior_score_selection() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("目标科研库"), "普通新增保护").unwrap();
    let sample = serde_json::from_value(
        json!({"path":fixture(),"adopt_current_evaluation":true,"adopt_content_template":true}),
    )
    .unwrap();
    commit(&ws, sample);
    let list = |kind| {
        ws.list_records(RecordQuery {
            kind: Some(kind),
            ..Default::default()
        })
        .unwrap()
        .items
    };
    let direction = list(Kind::Category).remove(0);
    let reference = list(Kind::Reference).remove(0);
    let link = list(Kind::Relation)
        .into_iter()
        .find(|item| item.fields.get("display_name_override") == Some(&json!("实验输入")))
        .unwrap();
    let attachment = list(Kind::Attachment).remove(0);
    let resource = Uuid::new_v4();
    let distinct_reference = Uuid::new_v4();
    let existing_topic = Uuid::new_v4();
    let old_eval = list(Kind::Evaluation).remove(0);
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":reference.id,"expect_revision":reference.revision,"fields":{"verification_status":"verified","doi":"10.0000/ra.portable","abstract":"本地核验摘要"}},
        {"action":"create","kind":"reference","id":distinct_reference,"fields":{"title":reference.title(),"type":"article","doi":"10.0000/ra.distinct","abstract":"人工确认的同名文献"}},
        {"action":"create","kind":"topic","id":existing_topic,"fields":{"title":"现场已有选题","direction_id":direction.id,"summary":"原选题说明"}},
        {"action":"create","kind":"resource","id":resource,"fields":{"title":"共享资源","type":"dataset","summary":"原有资料说明"}}
    ]})).unwrap();
    let other_reference = ws.record(distinct_reference).unwrap();
    let original_topic = ws.record(existing_topic).unwrap();
    let path = temp.path().join("普通新增结果包");
    let mut scores = old_eval.fields["scores"].clone();
    for score in scores.as_array_mut().unwrap() {
        score
            .as_object_mut()
            .unwrap()
            .remove("evidence_reference_ids");
    }
    write_package(
        &path,
        "direction",
        Some(Uuid::new_v4()),
        json!([{"local":"direction"}]),
        json!([
          {"record_key":"direction","kind":"category","op":"create","id":direction.id,"fields":{"title":"待采纳标题","role":"direction"}},
          {"record_key":"shared_ref","kind":"reference","op":"create","fields":{"type":"article","title":"相同 DOI 的新名称","doi":"https://doi.org/10.0000/RA.PORTABLE","abstract":"外部摘要候选"}},
          {"record_key":"shared_resource","kind":"resource","op":"create","id":resource,"fields":{"type":"dataset","title":"外部建议名称","summary":"外部说明候选"}},
          {"record_key":"ref_reuse","kind":"relation","op":"create","fields":{"from":{"local":"direction"},"from_type":"category","to":{"local":"shared_ref"},"to_type":"reference","relation_type":"reference_link"}},
          {"record_key":"resource_use","kind":"relation","op":"create","fields":{"from":{"local":"direction"},"from_type":"category","to":{"local":"shared_resource"},"to_type":"resource","relation_type":"resource_link"}},
          {"record_key":"attachment","kind":"attachment","op":"create","id":attachment.id,"fields":{"display_name":"建议的附件名","sha256":attachment.fields["sha256"],"size_bytes":attachment.fields["size_bytes"],"omitted":true}},
          {"record_key":"attachment_use","kind":"relation","op":"create","fields":{"from":{"local":"direction"},"from_type":"category","to":{"local":"attachment"},"to_type":"attachment","relation_type":"attachment_link","display_name_override":"外部改名","purpose":"外部用途"}},
          {"record_key":"score","kind":"evaluation","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","owner_role_at_evaluation":"direction","template_snapshot":old_eval.fields["template_snapshot"],"scores":scores}},
          {"record_key":"existing_topic","kind":"topic","op":"create","id":existing_topic,"fields":{"title":"现场已有选题","summary":"禁止覆盖选题简介","direction":{"local":"direction"}}},
          {"record_key":"new_topic","kind":"topic","op":"create","fields":{"title":"可正式新增的选题","direction":{"local":"direction"}}}
        ]),
    );
    let mut header: Value =
        serde_json::from_slice(&fs::read(path.join("manifest.json")).unwrap()).unwrap();
    header["source"]["task_id"] = json!(Uuid::new_v4());
    fs::write(
        path.join("manifest.json"),
        serde_json::to_vec(&header).unwrap(),
    )
    .unwrap();
    let original_fields = ws.record(direction.id).unwrap().fields;
    let request: ImportRequest =
        serde_json::from_value(json!({"path":path,"intent":"portable-create"})).unwrap();
    let conflict = ws.preview_import(request).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    assert_eq!(
        conflict.details["conflicts"][0]["candidates"][0]["id"],
        json!(reference.id)
    );
    let request: ImportRequest =
        serde_json::from_value(json!({"path":path,"intent":"portable-create",
        "reference_choices":{"shared_ref":{"action":"reuse","id":reference.id,"keep_incoming_pdfs":false}}}))
        .unwrap();
    let result = commit(&ws, request.clone());
    assert_eq!(result["changed"], true);
    assert_eq!(ws.record(direction.id).unwrap().fields, original_fields);
    assert_eq!(
        ws.record(reference.id).unwrap().fields["verification_status"],
        "verified"
    );
    assert_eq!(
        ws.record(reference.id).unwrap().fields["abstract"],
        "本地核验摘要"
    );
    assert_eq!(
        ws.record(resource).unwrap().fields["summary"],
        "原有资料说明"
    );
    assert_eq!(ws.record(attachment.id).unwrap(), attachment);
    assert_eq!(ws.record(link.id).unwrap(), link);
    assert_eq!(list(Kind::Reference).len(), 2);
    assert_eq!(ws.record(distinct_reference).unwrap(), other_reference);
    assert_eq!(other_reference.title(), reference.title());
    assert!(
        list(Kind::Relation)
            .iter()
            .any(|row| row.scope_id == Some(direction.id)
                && row.fields["relation_type"] == "reference_link"
                && row.fields["to_id"] == json!(reference.id))
    );
    assert_eq!(list(Kind::Evaluation).len(), 3);
    assert_eq!(list(Kind::Topic).len(), 2);
    assert_eq!(ws.record(existing_topic).unwrap(), original_topic);
    assert_eq!(commit(&ws, request)["changed"], false);
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn mapped_score_version_roundtrips_independently_of_the_historical_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let middle = Workspace::create(root.path().join("中转区"), "已有评分模板").unwrap();
    let package = fixture();
    let sample: Value =
        serde_json::from_slice(&fs::read(package.join("records.json")).unwrap()).unwrap();
    let row = sample["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["record_key"] == "score_template_v1")
        .unwrap();
    let mut definition = row["fields"].clone();
    definition["id"] = row["id"].clone();
    let original: Template = serde_json::from_value(definition.clone()).unwrap();
    definition["definition"]["dimensions"][0]["max"] = json!(12);
    let different: Template = serde_json::from_value(definition).unwrap();
    middle
        .create_template_version(Uuid::new_v4(), different)
        .unwrap();
    let mut mapped = original.clone();
    mapped.version = 3;
    middle
        .create_template_version(Uuid::new_v4(), mapped)
        .unwrap();
    assert_eq!(
        middle.preview_import(options(&package)).unwrap_err().code,
        "TEMPLATE_CONFLICT"
    );
    let mismatched = serde_json::from_value(json!({"path":package,
        "template_map":{"score_template_v1":{"id":original.id,"version":1}}}))
    .unwrap();
    assert_eq!(
        middle.preview_import(mismatched).unwrap_err().code,
        "INVALID_TEMPLATE"
    );
    let request = serde_json::from_value(
        json!({"path":package,"adopt_current_evaluation":true,"adopt_content_template":true,
        "template_map":{"score_template_v1":{"id":original.id,"version":3}}}),
    )
    .unwrap();
    commit(&middle, request);
    let scope = ExportScope {
        personal: true,
        ..Default::default()
    };
    let output = root.path().join("中转导出");
    middle
        .export_data(ExportRequest {
            path: output.clone(),
            format: ExportFormat::Directory,
            scope,
            limits: PackageLimits::default(),
        })
        .unwrap();
    let target = Workspace::create(root.path().join("接收区"), "独立接收").unwrap();
    commit(
        &target,
        serde_json::from_value(json!({"path":output,"adopt_current_evaluation":true})).unwrap(),
    );
    let record = target
        .list_records(RecordQuery {
            kind: Some(Kind::Category),
            ..Default::default()
        })
        .unwrap()
        .items
        .pop()
        .unwrap();
    let selected: Uuid =
        serde_json::from_value(record.fields["current_evaluation_id"].clone()).unwrap();
    let evaluation = target.record(selected).unwrap();
    assert_eq!(evaluation.fields["template_version"], 3);
    assert_eq!(evaluation.fields["template_snapshot"]["version"], 1);
    assert_eq!(target.evaluation_score(selected).unwrap().score, Some(6.0));
    let mut actual = target
        .list_records(RecordQuery {
            kind: Some(Kind::Evaluation),
            scope_id: Some(record.id),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .map(|item| {
            assert_eq!(item.fields["template_version"], 3);
            assert_eq!(item.fields["template_snapshot"]["version"], 1);
            target.evaluation_score(item.id).unwrap().score.unwrap() as i32
        })
        .collect::<Vec<_>>();
    actual.sort_unstable();
    assert_eq!(actual, [6, 8]);
    assert!(
        target
            .templates()
            .unwrap()
            .iter()
            .any(|item| item.id == original.id && item.version == 3)
    );
}

#[test]
fn snapshot_only_scores_roundtrip_and_explicit_template_version_mismatches_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let source =
        Workspace::create(temp.path().join("仅原始评分的来源"), "无本地绑定的评估").unwrap();
    let owner = Uuid::new_v4();
    let evaluation = Uuid::new_v4();
    let historical = Uuid::new_v4();
    let snapshot = json!({"title":"历史评分定义","template_id":historical,"version":2,"dimensions":[
        {"key":"benefit","title":"收益","min":0,"max":10,"direction":"higher_better","weight":1,"anchors":{}}
    ]});
    source.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":owner,"fields":{"role":"direction","title":"只保留原评分快照"}},
        {"action":"create","kind":"evaluation","id":evaluation,"fields":{"owner_id":owner,"owner_type":"category",
            "template_snapshot":snapshot,"scores":[{"dimension_key":"benefit","value":7}]}}
    ]})).unwrap();
    source
        .select_evaluation(
            Uuid::new_v4(),
            owner,
            source.record(owner).unwrap().revision,
            Some(evaluation),
        )
        .unwrap();
    let output = temp.path().join("原始快照目录");
    source
        .export_data(ExportRequest {
            path: output.clone(),
            format: ExportFormat::Directory,
            scope: ExportScope::default(),
            limits: Default::default(),
        })
        .unwrap();
    let wire: Value =
        serde_json::from_slice(&fs::read(output.join("records.json")).unwrap()).unwrap();
    let row = wire["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == json!(evaluation))
        .unwrap();
    assert!(row["fields"].get("template_version").is_none());
    assert!(row["fields"].get("template").is_none());
    let target = Workspace::create(temp.path().join("独立接收区"), "接收无绑定快照").unwrap();
    commit(
        &target,
        serde_json::from_value(
            json!({"path":output,"adopt_content_template":true,"adopt_current_evaluation":true}),
        )
        .unwrap(),
    );
    assert_eq!(
        target.record(owner).unwrap().fields["current_evaluation_id"],
        json!(evaluation)
    );
    assert_eq!(
        target.record(evaluation).unwrap().fields["template_snapshot"],
        snapshot
    );
    assert_eq!(
        target.evaluation_score(evaluation).unwrap().score,
        Some(7.0)
    );

    let package = fixture();
    let manifest: Value =
        serde_json::from_slice(&fs::read(package.join("manifest.json")).unwrap()).unwrap();
    let mut records: Value =
        serde_json::from_slice(&fs::read(package.join("records.json")).unwrap()).unwrap();
    let selected = records["records"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["record_key"] == "eval_old")
        .unwrap();
    assert_eq!(
        selected["fields"]["template"],
        json!({"local":"score_template_v1"})
    );
    selected["fields"]["template_version"] = json!(2);
    let error_path = temp.path().join("拒绝模板引用版本不符");
    fs::create_dir(&error_path).unwrap();
    let mut manifest = manifest;
    manifest["package_id"] = json!(Uuid::new_v4());
    let content = serde_json::to_vec(&records).unwrap();
    for file in manifest["files"].as_array_mut().unwrap() {
        let relative = file["path"].as_str().unwrap();
        if relative == "records.json" {
            file["size_bytes"] = json!(content.len());
            file["sha256"] = json!(format!("{:x}", Sha256::digest(&content)));
        } else {
            let destination = error_path.join(relative);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::copy(package.join(relative), destination).unwrap();
        }
    }
    fs::write(error_path.join("records.json"), content).unwrap();
    fs::write(
        error_path.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let before = target.info().unwrap();
    assert_eq!(
        target
            .preview_import(options(&error_path))
            .unwrap_err()
            .code,
        "INVALID_PACKAGE"
    );
    assert_eq!(target.info().unwrap(), before);
}

#[test]
fn package_local_markdown_links_are_mapped_and_create_structured_relations() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspace::create(root.path().join("工作区"), "正文引用").unwrap();
    let reference = Uuid::new_v4();
    let section = Uuid::new_v4();
    let package = root.path().join("正文引用包");
    write_package(
        &package,
        "direction",
        None,
        json!([{"local":"dir"}]),
        json!([
            {"record_key":"dir","op":"create","kind":"category","fields":{"role":"direction","title":"方向"}},
            {"record_key":"source","op":"create","kind":"reference","id":reference,"fields":{"title":"合成证据","type":"article"}},
            {"record_key":"overview","op":"create","kind":"section","id":section,"fields":{
                "owner":{"local":"dir"},"owner_type":"category","key":"overview","title":"方向概述","body_file":"content/overview.md"
            }}
        ]),
    );
    fs::create_dir(package.join("content")).unwrap();
    fs::write(
        package.join("content/overview.md"),
        "查看[证据](ref:local/source)。另见 [出处][文献] 和 [同一文献][文献]。\n\n[文献]: <REF:local/source> \"原始出处\"\n\n> ```md\n> [示例](REF:local/not-in-package)\n> ```\n\n`[代码](ref:local/also-not-in-package)`",
    )
    .unwrap();
    let result = commit(&ws, options(&package));
    assert_eq!(
        result["data"]["report"]["inferred_links"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let saved = ws.markdown(section).unwrap().body.unwrap();
    assert!(saved.contains(&format!("[证据](ref:{reference})")));
    assert!(saved.contains(&format!("[文献]: <REF:{reference}> \"原始出处\"")));
    assert!(saved.contains("[出处][文献] 和 [同一文献][文献]"));
    assert!(saved.contains("[示例](REF:local/not-in-package)"));
    assert!(saved.contains("[代码](ref:local/also-not-in-package)"));
    let records = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(section),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(records[0].fields["to_id"], json!(reference));
}

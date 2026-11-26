use research_core::{
    ExportFormat, ExportRequest, ExportScope, ImportRequest, Kind, PackageLimits, RecordQuery,
    RepairOptions, Template, Workspace,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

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
            {"record_key":"topic","id":topic_id,"kind":"topic","op":"create","fields":{"title":"新选题"}}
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
    let before = list();
    let frontier = before
        .iter()
        .find(|item| item.fields["key"] == "frontier")
        .unwrap();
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
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn even_unselected_update_records_reject_a_different_workspace() {
    let root = tempfile::tempdir().unwrap();
    let origin = Workspace::create(root.path().join("来源"), "同源快照").unwrap();
    let not_this_space = origin.info().unwrap().workspace_id;
    let ws = Workspace::create(root.path().join("目标"), "科研").unwrap();
    let parent = Uuid::new_v4();
    origin.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":parent,"fields":{"role":"direction","title":"已有方向"}}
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
    commit(
        &ws,
        serde_json::from_value(json!({"path":changed,"snapshot_fields":{
            (format!("record_{}",section.id)):["body"]
        }}))
        .unwrap(),
    );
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
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"resource","id":id,"fields":{"title":"样例语料","type":"dataset"}}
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
}

#[test]
fn ordinary_create_reuses_an_existing_object_and_its_empty_section_without_overwrite() {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspace::create(root.path().join("科研"), "保护已有数据").unwrap();
    let id = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":id,"fields":{"role":"direction","title":"原名称","summary":"保留旧简介"}}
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
    assert_eq!(ws.markdown(overview.id).unwrap().body.as_deref(), Some(""));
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
    let old_eval = list(Kind::Evaluation).remove(0);
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":reference.id,"expect_revision":reference.revision,"fields":{"verification_status":"verified","doi":"10.0000/ra.portable","abstract":"本地核验摘要"}},
        {"action":"create","kind":"resource","id":resource,"fields":{"title":"共享资源","type":"dataset","summary":"原有资料说明"}}
    ]})).unwrap();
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
    let request: ImportRequest =
        serde_json::from_value(json!({"path":path,"intent":"portable-create"})).unwrap();
    let original_fields = ws.record(direction.id).unwrap().fields;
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
    assert_eq!(list(Kind::Reference).len(), 1);
    assert_eq!(list(Kind::Evaluation).len(), 3);
    assert_eq!(list(Kind::Topic).len(), 1);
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
        "查看[证据](ref:local/source)。",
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
    assert!(
        ws.markdown(section)
            .unwrap()
            .body
            .unwrap()
            .contains(&format!("ref:{reference}"))
    );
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

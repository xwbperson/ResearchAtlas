use research_core::{
    BackupProgress, Draft, Error, Kind, RecordQuery, RepairOptions, TaskOptions, Workspace,
};
use serde_json::json;
use std::{fs, path::Path};
use uuid::Uuid;
mod common;

#[test]
fn backup_and_restore_cancellation_leave_destinations_reusable() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("源工作区"), "调研工作区").unwrap();
    let backup = temporary.path().join("完整备份.zip");
    let inspect_stage = |stage, code| {
        move |event: BackupProgress| {
            if event.stage == stage && (event.processed > 0 || stage == "publishing") {
                return Err(Error::new(code, "test observer cancelled operation"));
            }
            Ok(())
        }
    };
    let cancel_backup = inspect_stage("writing", "BACKUP_CANCELLED");
    let error = source
        .backup_observed(&backup, Some(&cancel_backup))
        .unwrap_err();
    assert_eq!(error.code, "BACKUP_CANCELLED");
    assert_eq!(fs::read_dir(temporary.path()).unwrap().count(), 1);
    source.backup(&backup).unwrap();
    let before = fs::read(&backup).unwrap();
    let preview = Workspace::inspect_backup(&backup).unwrap();
    let target = temporary.path().join("原有空目录");
    fs::create_dir(&target).unwrap();

    for stage in ["unpacking", "checking_files", "publishing"] {
        let cancel_restore = inspect_stage(stage, "RESTORE_CANCELLED");
        let error = Workspace::restore_backup_observed(
            &backup,
            &target,
            Some(&preview.plan),
            Some(&cancel_restore),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "RESTORE_CANCELLED");
        assert!(fs::read_dir(&target).unwrap().next().is_none());
        assert_eq!(fs::read_dir(temporary.path()).unwrap().count(), 3);
        assert_eq!(fs::read(&backup).unwrap(), before);
    }
    let restored =
        Workspace::restore_reviewed_backup(&backup, &target, Some(&preview.plan)).unwrap();
    assert_eq!(restored.info().unwrap().workspace_id, preview.workspace_id);
    assert!(restored.doctor().unwrap().healthy);
}

#[test]
fn backup_restores_workspace_identity_body_history_and_persistent_tasks() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("科研源"), "原始调研").unwrap();
    let direction = Uuid::new_v4();
    source.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"title":"研究方向","role":"direction","content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}}
    ]})).unwrap();
    let item = source
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["key"] == "frontier")
        .unwrap();
    source.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"update","id":item.id,"expect_revision":item.revision,"expect_body_hash":null,"body":""}
    ]})).unwrap();
    let item = source.record(item.id).unwrap();
    source.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"update","id":item.id,"expect_revision":item.revision,"expect_body_hash":item.body_hash,"body":"旧正文"}
    ]})).unwrap();
    let saved = source.markdown(item.id).unwrap();
    let relative = saved.record.body_path.clone().unwrap();
    let draft = source
        .save_draft(Draft {
            id: item.id,
            body: "基于旧正文的本地草稿".into(),
            base_revision: saved.record.revision,
            base_hash: saved.record.body_hash.clone(),
            saved_at: String::new(),
        })
        .unwrap();
    fs::write(source.root().join(&relative), "来自外部的新版本").unwrap();
    let task: TaskOptions =
        serde_json::from_value(json!({"target_id":direction,"create_topics":true})).unwrap();
    let task = source.register_task(Uuid::new_v4(), task).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/v0.1.4/examples/方向快照往返示例");
    let options: research_core::ImportRequest = serde_json::from_value(json!({
        "path":fixture,"adopt_content_template":true,"adopt_current_evaluation":true,
    }))
    .unwrap();
    let preview = source.preview_import(options.clone()).unwrap();
    source
        .apply_import(
            Uuid::new_v4(),
            options,
            preview["plan"].as_str().unwrap().into(),
        )
        .unwrap();
    let scored = source
        .list_records(RecordQuery {
            kind: Some(Kind::Category),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|record| {
            record
                .fields
                .get("current_evaluation_id")
                .is_some_and(|value| value.is_string())
        })
        .unwrap();
    let current =
        Uuid::parse_str(scored.fields["current_evaluation_id"].as_str().unwrap()).unwrap();
    let attachment = source
        .list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let asset = source.attachment_info(attachment.id).unwrap();
    assert_eq!(asset.availability, "available");
    let output = temporary.path().join("备份.zip");
    let backup = source.backup(&output).unwrap();
    assert_eq!(backup["format"], "research-topic-workspace-backup");
    assert_eq!(backup["draft_files"], 1);
    assert_eq!(Workspace::inspect_backup(&output).unwrap().draft_files, 1);
    let target = temporary.path().join("异地 工作区");
    let restored = Workspace::restore_backup(&output, &target).unwrap();
    assert_eq!(restored.info().unwrap(), source.info().unwrap());
    assert_eq!(restored.record(scored.id).unwrap(), scored);
    assert_eq!(
        json!(restored.templates().unwrap()),
        json!(source.templates().unwrap())
    );
    assert_eq!(
        restored.record(current).unwrap(),
        source.record(current).unwrap()
    );
    assert!((restored.evaluation_score(current).unwrap().score.unwrap() - 6.0).abs() < 1e-9);
    assert_eq!(restored.record(attachment.id).unwrap(), attachment);
    assert_eq!(restored.attachment_info(attachment.id).unwrap(), asset);
    assert_eq!(
        fs::read(restored.root().join(&asset.relative_path)).unwrap(),
        fs::read(source.root().join(&asset.relative_path)).unwrap()
    );
    assert_eq!(
        restored.research_task(task.payload.task_id).unwrap().status,
        "open"
    );
    assert_eq!(
        restored.markdown(item.id).unwrap().body.as_deref(),
        Some("来自外部的新版本")
    );
    assert_eq!(restored.draft(item.id).unwrap(), Some(draft));
    assert!(restored.doctor().unwrap().healthy);

    fs::remove_file(restored.root().join(&relative)).unwrap();
    let report = restored.doctor().unwrap();
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == "BODY_MISSING" && issue.record_id == Some(item.id))
    );
    let second = temporary.path().join("有缺失的备份.zip");
    assert_eq!(
        restored.backup(&second).unwrap_err().code,
        "BACKUP_INCONSISTENT"
    );
    assert!(!second.exists());

    let unavailable_capture = temporary.path().join("不存在的上级").join("故障现场.zip");
    assert!(
        restored
            .preview_repair(RepairOptions {
                capture: unavailable_capture,
                backup: None,
                record_id: Some(item.id),
                asset_sha256: None,
                source_file: None,
            })
            .is_err()
    );
    assert!(!restored.root().join(&relative).exists());
    assert_eq!(restored.info().unwrap(), source.info().unwrap());

    let capture = temporary.path().join("正文故障现场.zip");
    let repaired_backup = temporary.path().join("完整修复备份.zip");
    let plan = restored
        .preview_repair(RepairOptions {
            capture: capture.clone(),
            backup: Some(repaired_backup.clone()),
            record_id: Some(item.id),
            asset_sha256: None,
            source_file: None,
        })
        .unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(&capture).unwrap()).unwrap();
    let names: Vec<_> = archive.file_names().map(str::to_owned).collect();
    assert!(names.iter().any(|name| name.ends_with("workspace.sqlite")));
    assert!(names.iter().any(|name| name.starts_with("history/")));
    let header = names
        .iter()
        .find(|name| name.ends_with(".json") && !name.starts_with("history/"))
        .unwrap();
    let evidence: serde_json::Value =
        serde_json::from_reader(archive.by_name(header).unwrap()).unwrap();
    assert!(evidence.to_string().contains(&relative));
    assert!(
        Workspace::restore_backup(&capture, &temporary.path().join("拒绝将现场视为备份")).is_err()
    );
    assert!(!restored.root().join(&relative).exists());
    let result = restored.apply_repair(plan, true).unwrap();
    assert_eq!(result["doctor"]["healthy"], true);
    assert_eq!(result["backup"]["status"], "complete");
    let repaired =
        Workspace::restore_backup(&repaired_backup, &temporary.path().join("修复还原")).unwrap();
    assert!(repaired.doctor().unwrap().healthy);
    assert_eq!(
        repaired.info().unwrap().workspace_id,
        restored.info().unwrap().workspace_id
    );
    assert_eq!(
        repaired.markdown(item.id).unwrap().body,
        restored.markdown(item.id).unwrap().body
    );
    assert!(repaired.markdown(item.id).unwrap().body.is_some());
}

#[test]
fn independent_clone_keeps_records_and_cannot_replay_the_source_workspace_tasks() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("原区"), "源资料").unwrap();
    let direction = Uuid::new_v4();
    let operation = Uuid::new_v4();
    let input = json!({"operations":[{"action":"create","kind":"category","id":direction,
        "fields":{"title":"克隆测试方向","role":"direction"}}]});
    source.apply_batch(operation, input.clone()).unwrap();
    let task = source
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({
                "target_id": direction, "create_topics": true
            }))
            .unwrap(),
        )
        .unwrap();
    let copy = source
        .clone_to(&temporary.path().join("独立 副本"))
        .unwrap();
    assert_ne!(
        copy.info().unwrap().workspace_id,
        source.info().unwrap().workspace_id
    );
    assert_eq!(copy.info().unwrap().name, "独立 副本");
    assert_eq!(copy.record(direction).unwrap().id, direction);
    assert!(copy.doctor().unwrap().healthy);
    assert!(copy.research_tasks().unwrap().is_empty());
    assert_eq!(
        copy.research_task(task.payload.task_id).unwrap_err().code,
        "TASK_NOT_FOUND"
    );
    assert_eq!(
        copy.apply_batch(operation, input).unwrap_err().code,
        "WORKSPACE_MISMATCH"
    );
    assert_eq!(
        copy.operation_status(operation).unwrap_err().code,
        "WORKSPACE_MISMATCH"
    );
    assert_eq!(
        source.research_task(task.payload.task_id).unwrap().status,
        "open"
    );
    let backup = temporary.path().join("原区备份.zip");
    source.backup(&backup).unwrap();
    let preview = Workspace::inspect_backup(&backup).unwrap();
    let (restored_copy, published_id) = Workspace::restore_selected_backup_observed(
        &backup,
        &temporary.path().join("备份的独立副本"),
        true,
        Some(&preview.plan),
        None,
    )
    .unwrap();
    assert_eq!(published_id, restored_copy.info().unwrap().workspace_id);
    assert_ne!(
        restored_copy.info().unwrap().workspace_id,
        preview.workspace_id
    );
    assert_ne!(
        restored_copy.info().unwrap().workspace_id,
        copy.info().unwrap().workspace_id
    );
    assert_eq!(
        restored_copy.record(direction).unwrap(),
        source.record(direction).unwrap()
    );
    assert!(restored_copy.research_tasks().unwrap().is_empty());
    assert!(restored_copy.doctor().unwrap().healthy);
    let restored_original =
        Workspace::restore_backup(&backup, &temporary.path().join("备份还原")).unwrap();
    assert_eq!(
        restored_original.info().unwrap().workspace_id,
        preview.workspace_id
    );
    assert_eq!(
        restored_original
            .research_task(task.payload.task_id)
            .unwrap()
            .status,
        "open"
    );
    assert!(
        source
            .clone_to(&source.root().join("exports").join("嵌套克隆"))
            .is_err()
    );
}

#[test]
fn restore_rejects_a_changed_markdown_even_when_the_backup_file_manifest_matches() {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

    let temp = tempfile::tempdir().unwrap();
    let source = Workspace::create(temp.path().join("备份源"), "一致性验收").unwrap();
    let direction = Uuid::new_v4();
    let section = Uuid::new_v4();
    source
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"备份核对方向"}},
                {"action":"create","kind":"section","id":section,"fields":{"owner_id":direction,"owner_type":"category","key":"overview","title":"概述"},"body":""}
            ]}),
        )
        .unwrap();
    let body_path = source.record(section).unwrap().body_path.unwrap();
    let original = temp.path().join("原始正常备份.zip");
    source.backup(&original).unwrap();
    let mut zip = ZipArchive::new(fs::File::open(original).unwrap()).unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_reader(zip.by_name("backup.json").unwrap()).unwrap();
    let alternate = "测试环境的不同正文".as_bytes();
    let entry = manifest["files"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["path"] == body_path)
        .unwrap();
    entry["sha256"] = json!(format!("{:x}", Sha256::digest(alternate)));
    entry["size_bytes"] = json!(alternate.len());
    let input = temp.path().join("清单符合字节但偏离数据库.zip");
    let mut output = ZipWriter::new(fs::File::create(&input).unwrap());
    let options = SimpleFileOptions::default();
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).unwrap();
        let path = file.name().to_owned();
        output.start_file(&path, options).unwrap();
        let mut content = Vec::new();
        file.read_to_end(&mut content).unwrap();
        match path.as_str() {
            "backup.json" => serde_json::to_writer(&mut output, &manifest).unwrap(),
            path if path == body_path => output.write_all(alternate).unwrap(),
            _ => output.write_all(&content).unwrap(),
        }
    }
    output.finish().unwrap();
    let target = temp.path().join("禁止发布目标区");
    let error = Workspace::restore_backup(&input, &target).unwrap_err();
    assert_eq!(error.code, "BACKUP_INCONSISTENT");
    assert!(
        error.details["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["code"] == "BODY_HASH_MISMATCH"
                && issue["record_id"] == json!(section)
                && issue["path"] == body_path)
    );
    assert!(!target.exists());
    assert_eq!(source.markdown(section).unwrap().body.as_deref(), Some(""));
}

use research_core::{
    AttachmentAdd, Error, ExportFormat, ExportHistory, ExportProgress, ExportRequest, ExportScope,
    ImportHistoryQuery, ImportRequest, Kind, PackageLimits, RecordQuery, Workspace,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use uuid::Uuid;
mod common;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/v0.1.4/examples")
        .join(name)
}

fn apply(workspace: &Workspace, request: ImportRequest) -> Value {
    let preview = workspace.preview_import(request.clone()).unwrap();
    let token = preview["plan"].as_str().unwrap().to_owned();
    workspace
        .apply_import(Uuid::new_v4(), request, token)
        .unwrap()
}

#[test]
fn prompt_template_transfer_keeps_source_metadata_and_protects_local_edits() {
    let temp = tempfile::tempdir().unwrap();
    let source = Workspace::create(temp.path().join("source"), "模板来源").unwrap();
    let target = Workspace::create(temp.path().join("target"), "模板接收").unwrap();
    let id = Uuid::new_v4();
    let branch = Uuid::new_v4();
    let body = "请调研 {{research_goal}}。";
    source.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"prompt","id":id,"fields":{
            "title":"调研模板","applicable_to":["topic"],"output_mode":"markdown",
            "variables":[{"key":"research_goal","label":"目标","required":true,"default":"无线网络"}]
        },"body":body},
        {"action":"create","kind":"category","id":branch,"fields":{"title":"测试目录","role":"branch"}}
    ]})).unwrap();
    let original = source.record(id).unwrap();
    source.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":id,"expect_revision":original.revision,"fields":{"description":"来源版本说明"}}
    ]})).unwrap();
    let updated = source.record(id).unwrap();
    let export = |name: &str, roots: Vec<Uuid>| {
        let path = temp.path().join(name);
        source
            .export_data(ExportRequest {
                path: path.clone(),
                format: ExportFormat::Zip,
                scope: ExportScope {
                    roots,
                    ..Default::default()
                },
                limits: PackageLimits::default(),
            })
            .unwrap();
        ImportRequest {
            path,
            prompts_only: true,
            ..Default::default()
        }
    };

    let request = export("prompt.zip", vec![id]);
    let inspected = target
        .inspect_package(&request.path, &request.limits)
        .unwrap();
    assert_eq!(inspected["supports_prompt_import"], true);
    assert_eq!(inspected["records"][0]["source_revision"], updated.revision);
    let result = apply(&target, request);
    assert_eq!(result["data"]["report"]["records"][0]["action"], "create");
    let imported = target.markdown(id).unwrap();
    assert_eq!(imported.record.fields, updated.fields);
    assert_eq!(imported.record.revision, 1);
    assert_eq!(imported.body.as_deref(), Some(body));

    target
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"update","id":id,"expect_revision":imported.record.revision,
                 "expect_body_hash":imported.record.body_hash,"body":"本地编辑 {{research_goal}}。"}
            ]}),
        )
        .unwrap();
    let request = export("prompt-again.zip", vec![id]);
    let forced_merge = ImportRequest {
        snapshot_fields: [(format!("record_{id}"), vec!["body".into()])].into(),
        ..request.clone()
    };
    assert_eq!(
        target.preview_import(forced_merge).unwrap_err().code,
        "INVALID_IMPORT_OPTIONS"
    );
    let result = apply(&target, request);
    assert_eq!(result["data"]["report"]["records"][0]["action"], "reuse");
    assert_eq!(
        target.markdown(id).unwrap().body.as_deref(),
        Some("本地编辑 {{research_goal}}。")
    );

    let mixed = export("mixed.zip", vec![id, branch]);
    assert_eq!(
        target.inspect_package(&mixed.path, &mixed.limits).unwrap()["supports_prompt_import"],
        false
    );
    assert_eq!(
        target.preview_import(mixed).unwrap_err().code,
        "PROMPT_IMPORT_SCOPE"
    );
}

#[test]
fn cancelling_export_before_publication_leaves_no_output() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "导出取消").unwrap();
    apply(
        &workspace,
        ImportRequest {
            path: fixture("方向快照往返示例"),
            adopt_current_evaluation: true,
            adopt_content_template: true,
            ..Default::default()
        },
    );
    let before = workspace.info().unwrap();
    let cancelled = || Error::new("EXPORT_CANCELLED", "test observer cancelled export");
    let cancel_preview = |state| match state {
        ExportProgress::Gathering { records, .. } if records > 0 => Err(cancelled()),
        _ => Ok(()),
    };
    assert_eq!(
        workspace
            .preview_export_observed(
                ExportFormat::Zip,
                ExportScope::default(),
                PackageLimits::default(),
                Some(&cancel_preview)
            )
            .unwrap_err()
            .code,
        "EXPORT_CANCELLED"
    );

    for (format, name) in [
        (ExportFormat::Zip, "output.zip"),
        (ExportFormat::Directory, "bundle"),
        (ExportFormat::Html, "report.html"),
    ] {
        let path = temp.path().join(name);
        let request = ExportRequest {
            path: path.clone(),
            format,
            scope: ExportScope::default(),
            limits: PackageLimits::default(),
        };
        for cancel_when_writing in [true, false] {
            let written = std::cell::Cell::new(0);
            let observe = |state| match state {
                ExportProgress::Writing { bytes, total } => {
                    assert!(bytes >= written.get() && bytes <= total);
                    written.set(bytes);
                    if cancel_when_writing && bytes > 0 {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                }
                ExportProgress::Publishing => Err(cancelled()),
                _ => Ok(()),
            };
            let error = workspace
                .export_observed(request.clone(), None, Some(&observe))
                .unwrap_err();
            assert_eq!(error.code, "EXPORT_CANCELLED");
            assert!(written.get() > 0);
            assert!(!path.exists());
            assert!(!temp.path().join("report.html.assets").exists());
            assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
        }
        workspace.export_data(request).unwrap();
        assert!(path.exists());
        if format == ExportFormat::Directory {
            std::fs::remove_dir_all(path).unwrap();
        } else {
            std::fs::remove_file(path).unwrap();
        }
    }
    assert_eq!(workspace.info().unwrap(), before);
}

#[test]
fn directory_package_can_be_mounted_under_existing_unclassified_root() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "未分类目录").unwrap();
    let root = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","id":root,"kind":"category","fields":{"title":"未分类","role":"branch"}}
    ]})).unwrap();
    let request = ImportRequest {
        path: fixture("最小方向包示例"),
        unclassified_kind: Some(Kind::Category),
        ..Default::default()
    };
    let result = apply(&workspace, request);
    assert_eq!(result["data"]["target_parent_id"], json!(root));
    let rows = result["data"]["report"]["records"].as_array().unwrap();
    let direction = rows
        .iter()
        .find(|row| row["record_key"] == "dir_main")
        .unwrap()["target"]["id"]
        .as_str()
        .unwrap();
    let topic = rows
        .iter()
        .find(|row| row["record_key"] == "topic_a")
        .unwrap()["target"]["id"]
        .as_str()
        .unwrap();
    let direction = Uuid::parse_str(direction).unwrap();
    assert_eq!(workspace.record(direction).unwrap().scope_id, Some(root));
    assert_eq!(
        workspace
            .record(Uuid::parse_str(topic).unwrap())
            .unwrap()
            .scope_id,
        Some(direction)
    );
}

#[test]
fn large_category_zip_preserves_only_the_tree_through_preview_and_import() {
    use research_core::{ImportProgress, TreeQuery, dispatch, dispatch_with_import_observer};
    use std::collections::HashMap;
    use std::fs::File;
    use zip::{ZipWriter, write::SimpleFileOptions};

    const ROOTS: usize = 7;
    const BRANCHES: usize = 374;
    const DIRECTIONS: usize = 2327;
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "批量目录").unwrap();
    let source = temp.path().join("目录.zip");
    let branch_key = |index: usize| format!("branch_{index}");
    let mut records = Vec::with_capacity(BRANCHES + DIRECTIONS);
    for index in 0..BRANCHES {
        let mut fields = json!({"title":format!("领域 {index}"),"role":"branch"});
        if index >= ROOTS {
            fields["parent"] = json!({"local":branch_key((index - ROOTS) / 2)});
        }
        records.push(
            json!({"record_key":branch_key(index),"op":"create","kind":"category","fields":fields}),
        );
    }
    for index in 0..DIRECTIONS {
        records.push(json!({"record_key":format!("direction_{index}"),"op":"create","kind":"category","fields":{
            "title":format!("方向 {index}"),"role":"direction","parent":{"local":branch_key(index % BRANCHES)}
        }}));
    }
    records.reverse();
    let roots: Vec<_> = (0..ROOTS)
        .map(|index| json!({"local":branch_key(index)}))
        .collect();
    let manifest = json!({"format":"research-topic-package","schema_version":"1.0","package_id":Uuid::new_v4(),
        "package_type":"selection","title":"多根目录","source":{"kind":"manual"},
        "created_at":"2026-11-30T00:00:00Z","records_file":"records.json","roots":roots});
    let mut archive = ZipWriter::new(File::create(&source).unwrap());
    archive
        .start_file("manifest.json", SimpleFileOptions::default())
        .unwrap();
    serde_json::to_writer(&mut archive, &manifest).unwrap();
    archive
        .start_file("records.json", SimpleFileOptions::default())
        .unwrap();
    serde_json::to_writer(&mut archive, &json!({"records":records})).unwrap();
    drop(archive.finish().unwrap());

    let request = ImportRequest {
        path: source,
        mount_at_root: true,
        ..Default::default()
    };
    let before = workspace.info().unwrap();
    let cancel = |event: ImportProgress| {
        if event.stage == "snapshot" && event.processed > 0 {
            return Err(Error::new("IMPORT_CANCELLED", "cancelled by user"));
        }
        Ok(())
    };
    let error =
        dispatch_with_import_observer(&workspace, "import preview", json!(request), &cancel)
            .unwrap_err();
    assert_eq!(error.code, "IMPORT_CANCELLED");
    assert_eq!(workspace.info().unwrap(), before);

    let preview = workspace.preview_import(request.clone()).unwrap();
    let planned = preview["report"]["records"].as_array().unwrap();
    assert_eq!(planned.len(), BRANCHES + DIRECTIONS);
    assert_eq!(preview["report"]["root_count"], ROOTS);
    assert!(
        planned
            .iter()
            .all(|row| row["action"] == "create" && row["kind"] == "category")
    );
    assert_eq!(workspace.info().unwrap(), before);

    let operation = Uuid::new_v4();
    let result = workspace
        .apply_import(operation, request, preview["plan"].as_str().unwrap().into())
        .unwrap();
    assert_eq!(
        result["data"]["report"]["records"]
            .as_array()
            .unwrap()
            .len(),
        BRANCHES + DIRECTIONS
    );
    let roots_page = dispatch(
        &workspace,
        "history import-detail",
        json!({
            "operation_id":operation,"roots_only":true
        }),
    )
    .unwrap();
    assert_eq!(roots_page["total"], BRANCHES + DIRECTIONS);
    assert_eq!(roots_page["matched_total"], ROOTS);
    assert!(roots_page["next_offset"].is_null());
    let root_keys: std::collections::HashSet<_> = roots_page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            assert_eq!(row["root"], true);
            assert_eq!(row["role"], "branch");
            assert!(row["source_title"].as_str().unwrap().starts_with("领域 "));
            row["record_key"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(root_keys, (0..ROOTS).map(branch_key).collect());
    let tree = workspace.tree(TreeQuery::default()).unwrap();
    assert_eq!(tree.len(), BRANCHES + DIRECTIONS);
    assert_eq!(tree.iter().filter(|node| node.depth == 0).count(), ROOTS);
    assert!(tree.iter().any(|node| node.depth >= 5));
    let by_title: HashMap<_, _> = tree
        .iter()
        .map(|node| (node.record.title(), &node.record))
        .collect();
    for index in 0..BRANCHES {
        let record = by_title[format!("领域 {index}").as_str()];
        let parent =
            (index >= ROOTS).then(|| by_title[format!("领域 {}", (index - ROOTS) / 2).as_str()].id);
        assert_eq!(record.scope_id, parent, "{}", record.title());
        assert_eq!(record.fields["role"], "branch");
    }
    for index in 0..DIRECTIONS {
        let record = by_title[format!("方向 {index}").as_str()];
        let parent = by_title[format!("领域 {}", index % BRANCHES).as_str()];
        assert_eq!(record.scope_id, Some(parent.id), "{}", record.title());
        assert_eq!(record.fields["role"], "direction");
    }
    assert_eq!(workspace.info().unwrap().topic_count, 0);
    assert!(
        workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Section),
                ..Default::default()
            })
            .unwrap()
            .items
            .is_empty()
    );
    for entry in walkdir::WalkDir::new(workspace.root().join("content")) {
        assert!(!entry.unwrap().file_type().is_file());
    }
}

#[test]
fn import_preview_diagnoses_missing_workspace_settings_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "交换预览").unwrap();
    let request = ImportRequest {
        path: fixture("最小方向包示例"),
        mount_at_root: true,
        ..Default::default()
    };
    assert!(workspace.preview_import(request.clone()).is_ok());
    let unchanged = workspace
        .save_research_constraints(Uuid::new_v4(), Default::default())
        .unwrap();
    assert_eq!(unchanged["changed"], false);
    let database = workspace.root().join("data/workspace.sqlite");
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch("DROP TABLE workspace_settings")
        .unwrap();
    let original = std::fs::read(&database).unwrap();

    let error = workspace.preview_import(request.clone()).unwrap_err();
    assert_eq!(error.code, "WORKSPACE_SCHEMA_INCOMPLETE", "{error}");
    assert_eq!(
        error.details["missing_tables"],
        json!(["workspace_settings"])
    );
    let report = workspace.doctor().unwrap();
    assert!(!report.healthy);
    assert_eq!(report.issues[0].details["repairable"], true);
    assert_eq!(
        workspace.repair_schema(false).unwrap_err().code,
        "CONFIRMATION_REQUIRED"
    );
    assert_eq!(std::fs::read(&database).unwrap(), original);

    let result = workspace.repair_schema(true).unwrap();
    let backup = result["database_backup"].as_str().unwrap();
    assert_eq!(
        result["database_backup_sha256"],
        format!("{:x}", Sha256::digest(std::fs::read(backup).unwrap()))
    );
    let before_repair =
        rusqlite::Connection::open_with_flags(backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert!(
        before_repair
            .prepare("SELECT * FROM workspace_settings")
            .is_err()
    );
    let reopened = Workspace::open(workspace.root()).unwrap();
    assert_eq!(reopened.info().unwrap().workspace_revision, 0);
    assert_eq!(reopened.repair_schema(true).unwrap()["repaired"], false);
    assert!(reopened.doctor().unwrap().healthy);
    let imported = apply(&reopened, request);
    assert_eq!(imported["workspace_revision"], 1);
    assert!(reopened.doctor().unwrap().healthy);
}

#[test]
fn malformed_workspace_settings_are_diagnosed_without_replacing_the_table() {
    for mutation in [
        "ALTER TABLE workspace_settings RENAME COLUMN value TO saved_value;
         INSERT INTO workspace_settings(key,saved_value) VALUES ('legacy','true');",
        "DROP TABLE workspace_settings;
         CREATE TABLE workspace_settings(key TEXT PRIMARY KEY NOT NULL, value TEXT) STRICT;
         INSERT INTO workspace_settings(key,value) VALUES ('legacy','true');",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let workspace = Workspace::create(temp.path().join("workspace"), "设置表结构诊断").unwrap();
        let database = workspace.root().join("data/workspace.sqlite");
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute_batch(mutation)
            .unwrap();
        let before = std::fs::read(&database).unwrap();
        let error = Workspace::open(workspace.root()).unwrap_err();
        assert_eq!(error.code, "WORKSPACE_SCHEMA_INCOMPLETE");
        assert_eq!(
            error.details["malformed_tables"],
            json!(["workspace_settings"])
        );
        let reopened = Workspace::inspect(workspace.root()).unwrap();
        assert_eq!(
            reopened.doctor().unwrap().issues[0].details["repairable"],
            false
        );
        assert_eq!(
            reopened.repair_schema(true).unwrap_err().code,
            "WORKSPACE_SCHEMA_INCOMPLETE"
        );
        assert_eq!(std::fs::read(&database).unwrap(), before);
    }
}

#[test]
fn settings_repair_diagnosis_blocks_an_inconsistent_database_before_creating_a_copy() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "缺表和外键错误").unwrap();
    let database = workspace.root().join("data/workspace.sqlite");
    {
        let db = rusqlite::Connection::open(&database).unwrap();
        db.execute_batch("PRAGMA foreign_keys=OFF; DROP TABLE workspace_settings")
            .unwrap();
        db.execute(
            "INSERT INTO change_entries (operation_id,record_id,after_json) VALUES (?1,?2,'{}')",
            [Uuid::new_v4().to_string(), Uuid::new_v4().to_string()],
        )
        .unwrap();
    }
    let original = std::fs::read(&database).unwrap();
    let report = workspace.doctor().unwrap();
    let issue = &report.issues[0];
    assert!(!report.healthy);
    assert_eq!(issue.code, "WORKSPACE_SCHEMA_INCOMPLETE");
    assert_eq!(
        issue.details["missing_tables"],
        json!(["workspace_settings"])
    );
    assert_eq!(issue.details["repairable"], false);
    assert_eq!(issue.details["repair_blocker"]["code"], "WORKSPACE_CORRUPT");
    assert_eq!(
        workspace.repair_schema(true).unwrap_err().code,
        "WORKSPACE_CORRUPT"
    );
    assert_eq!(std::fs::read(&database).unwrap(), original);
    assert!(
        std::fs::read_dir(workspace.root().join(".workspace"))
            .unwrap()
            .all(|entry| {
                !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("workspace-before-schema-repair-")
            })
    );
}

#[test]
fn missing_core_tables_can_be_diagnosed_from_a_reopened_workspace() {
    for (drop, tables, revision) in [
        ("DROP TABLE records", vec!["records"], Some(0)),
        (
            "DROP TABLE workspace_meta; DROP TABLE workspace_settings",
            vec!["workspace_meta", "workspace_settings"],
            None,
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let workspace = Workspace::create(temp.path().join("workspace"), "缺表工作区").unwrap();
        let id = workspace.info().unwrap().workspace_id;
        let database = workspace.root().join("data/workspace.sqlite");
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute_batch(&format!("PRAGMA foreign_keys=OFF; {drop}"))
            .unwrap();
        let original = std::fs::read(&database).unwrap();

        let error = Workspace::open(workspace.root()).unwrap_err();
        assert_eq!(error.code, "WORKSPACE_SCHEMA_INCOMPLETE");
        assert_eq!(error.details["missing_tables"], json!(tables));

        let inspected = Workspace::inspect(workspace.root()).unwrap();
        let info = inspected.inspect_recovery_info().unwrap();
        assert_eq!(info.workspace_id, id);
        assert_eq!(info.workspace_revision, revision);
        let report = inspected.doctor().unwrap();
        assert_eq!(report.workspace_id, id);
        assert!(!report.healthy);
        assert_eq!(report.issues[0].details["missing_tables"], json!(tables));
        assert_eq!(report.issues[0].details["repairable"], false);
        assert_eq!(
            inspected.repair_schema(true).unwrap_err().code,
            "WORKSPACE_SCHEMA_INCOMPLETE"
        );
        assert_eq!(std::fs::read(&database).unwrap(), original);
    }
}

#[test]
fn missing_workspace_settings_with_saved_values_requires_a_complete_backup() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "已保存设置").unwrap();
    workspace
        .save_research_constraints(
            Uuid::new_v4(),
            research_core::ResearchConstraints {
                goal: "保留科研目标".into(),
                ..Default::default()
            },
        )
        .unwrap();
    let database = workspace.root().join("data/workspace.sqlite");
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch("DROP TABLE workspace_settings")
        .unwrap();
    let original = std::fs::read(&database).unwrap();
    let report = workspace.doctor().unwrap();
    assert_eq!(report.issues[0].details["repairable"], false);
    assert_eq!(
        workspace.repair_schema(true).unwrap_err().code,
        "WORKSPACE_SETTINGS_RECOVERY_REQUIRED"
    );
    assert_eq!(std::fs::read(&database).unwrap(), original);
}

#[test]
fn scoped_history_exports_keep_public_versions_and_exclude_previously_private_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("源工作区"), "历史选区").unwrap();
    let direction = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"title":"方向","role":"direction","content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}}
    ]})).unwrap();
    let section = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["key"] == "overview")
        .unwrap();
    let edit = |fields: Value, body: Option<&str>| {
        let current = workspace.record(section.id).unwrap();
        let operation = Uuid::new_v4();
        let mut item = json!({"action":"update","id":section.id,"expect_revision":current.revision,"fields":fields});
        if let Some(body) = body {
            item["body"] = json!(body);
            item["expect_body_hash"] = json!(current.body_hash);
        }
        workspace
            .apply_batch(operation, json!({"operations":[item]}))
            .unwrap();
        operation
    };
    let secret = "曾被标为个人的正文";
    edit(json!({"personal":true}), Some(secret));
    edit(json!({"personal":false}), None);
    let secret_snapshot = edit(json!({}), Some("公开旧版正文"));
    let public_snapshot = edit(json!({}), Some("公开当前正文"));
    let scope = ExportScope {
        roots: vec![section.id],
        ..Default::default()
    };
    let source = workspace.info().unwrap();
    let write = |name: &str, format: ExportFormat, scope: ExportScope| {
        workspace.export_data(ExportRequest {
            path: temp.path().join(name),
            format,
            scope,
            limits: Default::default(),
        })
    };
    write("普通底稿", ExportFormat::Directory, scope.clone()).unwrap();
    assert!(!temp.path().join("普通底稿/reports").exists());
    assert!(!temp.path().join("普通底稿/specifications").exists());
    let extras = ExportScope {
        history: true,
        specifications: true,
        ..scope
    };
    let preview = workspace
        .preview_export(extras.clone(), Default::default())
        .unwrap();
    assert_eq!(preview["history"]["body_versions"], 1);
    assert!(preview["history"]["omitted"].as_u64().unwrap() > 0);
    assert_eq!(preview["includes_personal_notes"], false);
    assert_eq!(preview["includes_specifications"], true);
    let result = write("附历史", ExportFormat::Directory, extras.clone()).unwrap();
    assert_eq!(result["preview"]["history"], preview["history"]);
    let exported = temp.path().join("附历史");
    let report: Value =
        serde_json::from_slice(&std::fs::read(exported.join("reports/history.json")).unwrap())
            .unwrap();
    let changes = report["changes"].as_array().unwrap();
    assert_eq!(
        changes.len() as u64,
        preview["history"]["changes"].as_u64().unwrap()
    );
    assert!(
        changes
            .iter()
            .all(|item| item["record_id"] == json!(section.id))
    );
    let prior = format!("reports/history/{public_snapshot}/{}.md", section.id);
    let private = format!("reports/history/{secret_snapshot}/{}.md", section.id);
    assert_eq!(
        std::fs::read_to_string(exported.join(&prior)).unwrap(),
        "公开旧版正文"
    );
    assert!(!exported.join(&private).exists());
    assert_eq!(
        std::fs::read(exported.join("specifications/CLI.md")).unwrap(),
        include_bytes!("../../../specifications/CLI.md")
    );
    let inspected = workspace
        .inspect_package(&exported, &Default::default())
        .unwrap();
    assert!(
        inspected["manifest"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["path"] == prior)
    );
    assert!(
        inspected["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "template")
    );
    let target = Workspace::create(temp.path().join("接收区"), "导入").unwrap();
    apply(
        &target,
        ImportRequest {
            path: exported,
            ..Default::default()
        },
    );
    assert_eq!(
        target.markdown(section.id).unwrap().body.as_deref(),
        Some("公开当前正文")
    );
    assert!(target.historical_body(public_snapshot, section.id).is_err());
    assert_eq!(workspace.info().unwrap(), source);
    let included = write(
        "明确包含个人",
        ExportFormat::Directory,
        ExportScope {
            personal: true,
            ..extras.clone()
        },
    )
    .unwrap();
    assert_eq!(included["preview"]["includes_personal_notes"], true);
    assert_eq!(
        std::fs::read_to_string(temp.path().join("明确包含个人").join(&private)).unwrap(),
        secret
    );
    assert_eq!(
        write("不适用.csv", ExportFormat::Csv, extras.clone())
            .unwrap_err()
            .code,
        "INVALID_EXPORT"
    );
    let history_file = workspace
        .root()
        .join(format!("history/{public_snapshot}/{}.md", section.id));
    let size = std::fs::metadata(&history_file).unwrap().len() as usize;
    std::fs::write(history_file, vec![b'x'; size]).unwrap();
    assert_eq!(
        write("损坏历史.zip", ExportFormat::Zip, extras)
            .unwrap_err()
            .code,
        "FILE_CHANGED"
    );
    assert!(!temp.path().join("损坏历史.zip").exists());
}

#[test]
fn update_preset_exports_only_selected_baselines_and_returns_to_the_original_workspace() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("源工作区"), "正文更新").unwrap();
    let unrelated_workspace =
        Workspace::create(temporary.path().join("其他工作区"), "独立接收区").unwrap();
    let direction = Uuid::new_v4();
    let resource = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"title":"选中方向","role":"direction","content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}},
        {"action":"create","kind":"resource","id":resource,"fields":{"title":"尚无说明的数据集","type":"dataset"}}
    ]})).unwrap();
    let sections = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items;
    let section = sections
        .iter()
        .find(|item| item.fields["key"] == "overview")
        .unwrap();
    let personal = sections
        .iter()
        .find(|item| item.fields["personal"] == true)
        .unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"update","id":section.id,"expect_revision":section.revision,
                 "expect_body_hash":section.body_hash,"body":"原始研究正文"},
                {"action":"update","id":personal.id,"expect_revision":personal.revision,
                 "expect_body_hash":personal.body_hash,"body":"未选中的私密笔记"}
            ]}),
        )
        .unwrap();
    let original = workspace.markdown(section.id).unwrap();
    let before = workspace.info().unwrap();
    let scope = ExportScope {
        roots: vec![section.id, resource, section.id],
        update_bodies: true,
        ..Default::default()
    };
    let preview = workspace
        .preview_export(scope.clone(), Default::default())
        .unwrap();
    assert_eq!(preview["package_type"], "update");
    assert_eq!(preview["records"], 2);
    let targets = preview["update_targets"].as_array().unwrap();
    assert!(targets.iter().any(|item| item["id"] == json!(section.id)
        && item["expect_body_hash"] == json!(original.actual_hash)
        && item["expect_revision"] == original.record.revision));
    assert!(
        targets
            .iter()
            .any(|item| item["id"] == json!(resource) && item["expect_body_hash"].is_null())
    );
    let directory = temporary.path().join("更新底稿");
    let zip = temporary.path().join("更新底稿.zip");
    for (format, path) in [
        (ExportFormat::Directory, &directory),
        (ExportFormat::Zip, &zip),
    ] {
        workspace
            .export_data(ExportRequest {
                path: path.clone(),
                format,
                scope: scope.clone(),
                limits: Default::default(),
            })
            .unwrap();
        let inspected = workspace
            .inspect_package(path, &Default::default())
            .unwrap();
        assert_eq!(inspected["manifest"]["package_type"], "update");
        assert_eq!(
            inspected["manifest"]["source_workspace_id"],
            json!(before.workspace_id)
        );
        assert!(inspected["manifest"]["source"].get("task_id").is_none());
        assert_eq!(inspected["manifest"]["roots"].as_array().unwrap().len(), 2);
        assert!(!inspected.to_string().contains(&personal.id.to_string()));
    }
    assert_eq!(workspace.info().unwrap(), before);
    let read_json = |path: &str| {
        serde_json::from_slice::<Value>(&std::fs::read(directory.join(path)).unwrap()).unwrap()
    };
    let write_json = |path: &str, value: &Value| {
        std::fs::write(
            directory.join(path),
            serde_json::to_vec_pretty(value).unwrap(),
        )
        .unwrap()
    };
    assert!(directory.join("README.md").is_file());
    assert!(
        directory
            .join("specifications/manifest.schema.json")
            .is_file()
    );
    assert_eq!(
        read_json("specifications/update-targets.json")["targets"],
        preview["update_targets"]
    );
    let section_body = format!("content/{}.md", section.id);
    let resource_body = format!("content/{resource}.md");
    assert_eq!(
        std::fs::read_to_string(directory.join(&section_body)).unwrap(),
        "原始研究正文"
    );
    assert_eq!(
        std::fs::metadata(directory.join(&resource_body))
            .unwrap()
            .len(),
        0
    );
    let request = ImportRequest {
        path: directory.clone(),
        ..Default::default()
    };
    let untouched = apply(&workspace, request.clone());
    assert_eq!(untouched["changed"], false);
    assert_eq!(workspace.markdown(resource).unwrap().state, "unregistered");
    let mut records = read_json("records.json");
    for item in records["records"].as_array_mut().unwrap() {
        item["fields"]["body_file"] = if item["id"] == json!(resource) {
            json!(resource_body)
        } else {
            json!(section_body)
        };
    }
    write_json("records.json", &records);
    std::fs::write(directory.join(&section_body), "回写后的研究正文").unwrap();
    std::fs::write(directory.join(&resource_body), "首次登记的数据集说明").unwrap();
    let mut manifest = read_json("manifest.json");
    manifest["package_id"] = json!(Uuid::new_v4());
    manifest["source"]["kind"] = json!("ai");
    manifest.as_object_mut().unwrap().remove("files");
    write_json("manifest.json", &manifest);
    assert_eq!(
        unrelated_workspace
            .preview_import(request.clone())
            .unwrap_err()
            .code,
        "WORKSPACE_MISMATCH"
    );
    assert_eq!(apply(&workspace, request.clone())["changed"], true);
    assert_eq!(
        workspace.markdown(section.id).unwrap().body.as_deref(),
        Some("回写后的研究正文")
    );
    assert_eq!(
        workspace.markdown(resource).unwrap().body.as_deref(),
        Some("首次登记的数据集说明")
    );
    assert_eq!(
        workspace.markdown(personal.id).unwrap().body.as_deref(),
        Some("未选中的私密笔记")
    );
    manifest["package_id"] = json!(Uuid::new_v4());
    write_json("manifest.json", &manifest);
    assert_eq!(
        workspace.preview_import(request).unwrap_err().code,
        "REVISION_CONFLICT"
    );
    assert!(workspace.doctor().unwrap().healthy);
}

#[test]
fn update_preset_protects_personal_and_unregistered_body_baselines() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "保护检查").unwrap();
    let direction = Uuid::new_v4();
    let resource = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"title":"方向","role":"direction","content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}},
        {"action":"create","kind":"resource","id":resource,"fields":{"title":"占位资料","type":"dataset"}}
    ]})).unwrap();
    let personal = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["personal"] == true)
        .unwrap();
    let scope = ExportScope {
        roots: vec![personal.id],
        update_bodies: true,
        ..Default::default()
    };
    assert_eq!(
        workspace
            .preview_export(scope.clone(), Default::default())
            .unwrap_err()
            .code,
        "PERSONAL_EXPORT_REQUIRED"
    );
    assert_eq!(
        workspace
            .preview_export(
                ExportScope {
                    personal: true,
                    ..scope
                },
                Default::default()
            )
            .unwrap()["includes_personal_notes"],
        true
    );
    let path = workspace
        .root()
        .join(format!("content/resources/{resource}/description.md"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "工作区外部编辑器新增的文件").unwrap();
    assert_eq!(
        workspace
            .preview_export(
                ExportScope {
                    roots: vec![resource],
                    update_bodies: true,
                    ..Default::default()
                },
                Default::default()
            )
            .unwrap_err()
            .code,
        "BODY_CONFLICT"
    );
}

#[test]
fn reading_reports_keep_markdown_and_export_relative_verified_attachments() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "读者报告").unwrap();
    apply(&workspace, serde_json::from_value(json!({
        "path": fixture("方向快照往返示例"), "adopt_current_evaluation": true, "adopt_content_template": true
    })).unwrap());
    let records = |kind| {
        workspace
            .list_records(RecordQuery {
                kind: Some(kind),
                ..Default::default()
            })
            .unwrap()
            .items
    };
    let direction = records(Kind::Category).pop().unwrap();
    let section = records(Kind::Section)
        .into_iter()
        .find(|record| record.scope_id == Some(direction.id))
        .unwrap();
    let reference = records(Kind::Reference).pop().unwrap();
    let attachment = records(Kind::Attachment).pop().unwrap();
    let body = format!(
        "公式 $\\alpha + 1$\n\n| 名称 | 值 |\n| --- | --- |\n| 中文 | \"引号\" |\n\n[材料](attachment:{attachment})、[附件引用][资料]。\n\n<rEF:{reference}>\n\n[资料]: <ATTACHMENT:{attachment}> \"材料说明\"\n\n> ```md\n> [代码示例](attachment:{attachment})\n> ```\n",
        attachment = attachment.id,
        reference = reference.id
    );
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{
        "action":"update","id":section.id,"expect_revision":section.revision,"expect_body_hash":section.body_hash,"body":body
    }]})).unwrap();
    let scope = ExportScope {
        roots: vec![direction.id],
        ..Default::default()
    };
    let revision = workspace.info().unwrap().workspace_revision;
    let report = temporary.path().join("方向 # 报告.md");
    let request = ExportRequest {
        path: report.clone(),
        scope: scope.clone(),
        format: ExportFormat::Markdown,
        limits: PackageLimits::default(),
    };
    let descriptor = workspace.export_data(request.clone()).unwrap();
    assert_eq!(descriptor["attachment_files"], 1);
    let companion = report.with_extension("assets");
    let paths = std::fs::read_dir(&companion)
        .unwrap()
        .collect::<std::io::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(paths.len(), 1);
    let asset = &paths[0];
    assert_eq!(
        std::fs::read(asset.path()).unwrap(),
        std::fs::read(fixture("方向快照往返示例").join("assets/example.txt")).unwrap()
    );
    let markdown = std::fs::read_to_string(&report).unwrap();
    assert!(markdown.contains(r"公式 $\alpha + 1$"));
    assert!(markdown.contains("| 中文 | \"引号\" |"));
    assert!(markdown.contains("当前评分 6.00 / 10"));
    assert!(markdown.contains(&format!(
        "[材料](%E6%96%B9%E5%90%91%20%23%20%E6%8A%A5%E5%91%8A.assets/{})",
        asset.file_name().display()
    )));
    assert!(markdown.contains(&format!("[文献](<#reference-{}>)", reference.id)));
    assert!(markdown.contains("[附件引用][资料]"));
    assert!(markdown.contains(&format!(
        "[资料]: <%E6%96%B9%E5%90%91%20%23%20%E6%8A%A5%E5%91%8A.assets/{}> \"材料说明\"",
        asset.file_name().display()
    )));
    assert!(markdown.contains(&format!("[代码示例](attachment:{})", attachment.id)));
    assert_eq!(
        workspace.export_data(request).unwrap_err().code,
        "OUTPUT_EXISTS"
    );

    let csv = temporary.path().join("方向.csv");
    workspace
        .export_data(ExportRequest {
            path: csv.clone(),
            scope: scope.clone(),
            format: ExportFormat::Csv,
            limits: PackageLimits::default(),
        })
        .unwrap();
    let csv = std::fs::read_to_string(csv).unwrap();
    assert!(csv.starts_with('\u{feff}'));
    assert!(csv.contains("| 中文 | \"\"引号\"\" |\n"));
    let omitted = temporary.path().join("无附件.md");
    let result = workspace
        .export_data(ExportRequest {
            path: omitted.clone(),
            scope: ExportScope {
                asset_bytes: false,
                ..scope
            },
            format: ExportFormat::Markdown,
            limits: PackageLimits::default(),
        })
        .unwrap();
    assert!(result["attachment_directory"].is_null());
    assert!(!omitted.with_extension("assets").exists());
    assert!(
        std::fs::read_to_string(omitted)
            .unwrap()
            .contains(&format!("[材料](#attachment-{})", attachment.id))
    );
    assert_eq!(workspace.info().unwrap().workspace_revision, revision);
}

#[test]
fn split_markdown_reports_group_pages_and_keep_relative_links_after_moving() {
    use std::fs;

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "多文件报告").unwrap();
    apply(
        &workspace,
        ImportRequest {
            path: fixture("方向快照往返示例"),
            adopt_current_evaluation: true,
            adopt_content_template: true,
            ..Default::default()
        },
    );
    let first = |kind| {
        workspace
            .list_records(RecordQuery {
                kind: Some(kind),
                ..Default::default()
            })
            .unwrap()
            .items
            .remove(0)
    };
    let direction = first(Kind::Category);
    let reference = first(Kind::Reference);
    let attachment = first(Kind::Attachment);
    let sections = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction.id),
            ..Default::default()
        })
        .unwrap()
        .items;
    let overview = sections
        .iter()
        .find(|item| item.fields["key"] == "overview")
        .unwrap();
    let frontier = sections
        .iter()
        .find(|item| item.fields["key"] == "frontier")
        .unwrap();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":overview.id,"expect_revision":overview.revision,"expect_body_hash":overview.body_hash,
         "body":format!("公开概述内容\n\n[材料](attachment:{})\n\n<ref:{}>",attachment.id,reference.id)},
        {"action":"update","id":frontier.id,"expect_revision":frontier.revision,"expect_body_hash":frontier.body_hash,"body":"公开前沿内容"},
        {"action":"create","kind":"section","fields":{"owner_id":direction.id,"owner_type":"category",
         "title":"导出筛选测试","key":"private_runtime","personal":true},"body":"私人正文不应出现在报告中"}
    ]})).unwrap();
    let revision = workspace.info().unwrap().workspace_revision;
    let scope = ExportScope {
        roots: vec![direction.id],
        title: Some("中文 [目录]".into()),
        ..Default::default()
    };
    for (format, path_name) in [
        (ExportFormat::MarkdownObjects, "分对象报告"),
        (ExportFormat::MarkdownSections, "分板块报告"),
    ] {
        let preview = workspace
            .preview_export_format(format, scope.clone(), Default::default())
            .unwrap();
        let path = temporary.path().join(path_name);
        let request = ExportRequest {
            path: path.clone(),
            format,
            scope: scope.clone(),
            limits: Default::default(),
        };
        let result = workspace.export_data(request.clone()).unwrap();
        assert_eq!(result["report_files"], preview["report_files"]);
        assert_eq!(result["bytes"], preview["bytes"]);
        assert_eq!(result["attachment_files"], 1);
        assert_eq!(
            workspace.export_data(request).unwrap_err().code,
            "OUTPUT_EXISTS"
        );
        let moved = temporary.path().join(format!("{path_name} 移动后"));
        fs::rename(&path, &moved).unwrap();
        let index = fs::read_to_string(moved.join("index.md")).unwrap();
        assert!(index.contains(r"中文 \[目录\]"));
        let pages = fs::read_dir(moved.join("pages"))
            .unwrap()
            .collect::<std::io::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(preview["report_files"], pages.len() + 1);
        for page in &pages {
            assert!(index.contains(&format!("<pages/{}>", page.file_name().to_string_lossy())));
            let text = fs::read_to_string(page.path()).unwrap();
            assert!(text.contains("[返回目录](<../index.md>)"));
            assert!(!text.contains("私人正文不应出现在报告中"));
        }
        let object_page = moved.join(format!("pages/category-{}.md", direction.id));
        let overview_page = moved.join(format!("pages/section-{}.md", overview.id));
        let frontier_page = moved.join(format!("pages/section-{}.md", frontier.id));
        let page = if format == ExportFormat::MarkdownObjects {
            assert!(!overview_page.exists());
            assert!(!frontier_page.exists());
            assert!(
                fs::read_to_string(&object_page)
                    .unwrap()
                    .contains("公开前沿内容")
            );
            object_page
        } else {
            assert!(
                !fs::read_to_string(&object_page)
                    .unwrap()
                    .contains("公开概述内容")
            );
            assert!(
                fs::read_to_string(&frontier_page)
                    .unwrap()
                    .contains("公开前沿内容")
            );
            overview_page
        };
        let text = fs::read_to_string(page).unwrap();
        assert!(text.contains("公开概述内容"));
        let reference_page = format!("reference-{}.md", reference.id);
        assert!(text.contains(&format!("[文献](<{reference_page}>)")));
        assert!(moved.join("pages").join(reference_page).is_file());
        let assets = fs::read_dir(moved.join("assets"))
            .unwrap()
            .collect::<std::io::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(assets.len(), 1);
        assert!(text.contains(&format!(
            "[材料](../assets/{})",
            assets[0].file_name().to_string_lossy()
        )));
        assert_eq!(
            fs::read(assets[0].path()).unwrap(),
            fs::read(fixture("方向快照往返示例").join("assets/example.txt")).unwrap()
        );
        let bytes: u64 = walkdir::WalkDir::new(&moved)
            .into_iter()
            .map(Result::unwrap)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| entry.metadata().unwrap().len())
            .sum();
        assert_eq!(preview["bytes"], bytes);
    }
    assert_eq!(workspace.info().unwrap().workspace_revision, revision);
}

#[test]
fn html_report_keeps_scoped_content_and_attachment_links_safe_and_portable() {
    use std::fs;

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "离线阅读").unwrap();
    apply(&workspace, serde_json::from_value(json!({
        "path": fixture("方向快照往返示例"), "adopt_current_evaluation": true, "adopt_content_template": true
    })).unwrap());
    let first = |kind| {
        workspace
            .list_records(RecordQuery {
                kind: Some(kind),
                ..Default::default()
            })
            .unwrap()
            .items
            .remove(0)
    };
    let direction = first(Kind::Category);
    let reference = first(Kind::Reference);
    let source = temporary.path().join("示意.gif");
    let html_asset = temporary.path().join("原始网页.html");
    let html_bytes = b"<title>original attachment</title><script>window.reportCheck=true</script>";
    let bytes = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
    fs::write(&source, bytes).unwrap();
    fs::write(&html_asset, html_bytes).unwrap();
    let uploaded = workspace
        .add_attachments(
            Uuid::new_v4(),
            AttachmentAdd {
                paths: vec![source.clone(), html_asset.clone()],
                owner_id: Some(direction.id),
                expect_revision: None,
                folder_id: None,
            },
        )
        .unwrap();
    let image = uploaded["data"]["results"][0]["id"].as_str().unwrap();
    let copied_html = uploaded["data"]["results"][1]["id"].as_str().unwrap();
    fs::remove_file(source).unwrap();
    fs::remove_file(html_asset).unwrap();
    let sections = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction.id),
            ..Default::default()
        })
        .unwrap()
        .items;
    let section = sections
        .iter()
        .find(|row| row.fields["personal"] != true)
        .unwrap();
    let topic = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{
        "action":"create","kind":"topic","id":topic,"fields":{"title":"同范围选题","direction_id":direction.id}
    }]})).unwrap();
    let private = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|row| row.fields["personal"] == true)
        .unwrap();
    let body = format!(
        r#"研究正文

| 数据 | 值 |
| --- | --- |
| 温度 | 20 |

![本地图](attachment:{image})

[图像下载](attachment:{image})

[网页原件](attachment:{copied_html})

<ref:{}>

[论文来源](https://example.invalid/report?x=1&y=2)

![远程替代文字](https://example.invalid/image.png)

<script>window.reportCheck = true</script>

<iframe src="https://example.invalid/embed"></iframe>

[脚本格式文本](javascript:reportCheck)

[绝对路径文本](file:///C:/temp/example.txt)

[上级路径文本](../example.txt)

[伪造锚点文本](#missing)
"#,
        reference.id
    );
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":section.id,"expect_revision":section.revision,"expect_body_hash":section.body_hash,"body":body},
        {"action":"update","id":private.id,"expect_revision":private.revision,"expect_body_hash":private.body_hash,"body":"仅个人可见的验收字串"}
    ]})).unwrap();
    let before = workspace.info().unwrap();
    let path = temporary.path().join("无线 # 报告.html");
    let request = ExportRequest {
        path: path.clone(),
        format: ExportFormat::Html,
        scope: ExportScope {
            title: Some("研究 <离线> & \"中文\"".into()),
            roots: vec![direction.id],
            ..Default::default()
        },
        limits: PackageLimits::default(),
    };
    let result = workspace.export_data(request.clone()).unwrap();
    let output = fs::read_to_string(&path).unwrap();
    assert_eq!(result["format"], "html");
    assert!(output.contains("<title>研究 &lt;离线&gt; &amp; &quot;中文&quot;</title>"));
    assert!(output.contains("<nav aria-label=\"报告目录\">"));
    assert!(output.contains(&format!("href=\"#category-{}\"", direction.id)));
    assert!(output.contains(&format!("<section id=\"reference-{}\"", reference.id)));
    assert!(output.contains(&format!("href=\"#reference-{}\"", reference.id)));
    assert!(output.contains("<td>温度</td>"));
    assert!(output.contains("当前评分 6.00 / 10"));
    assert!(output.contains("href=\"https://example.invalid/report?x=1&amp;y=2\""));
    assert!(output.contains("远程替代文字"));
    assert!(output.contains("&lt;script&gt;window.reportCheck"));
    assert!(!output.contains("<script"));
    assert!(!output.contains("<iframe"));
    assert!(!output.contains("<img src=\"https://"));
    assert!(!output.contains("href=\"javascript:"));
    assert!(!output.contains("href=\"file:"));
    assert!(!output.contains("href=\"../"));
    assert!(!output.contains("href=\"#missing"));
    assert!(!output.contains("仅个人可见的验收字串"));
    let companion = temporary.path().join("无线 # 报告.html.assets");
    let stored_html = fs::read_dir(&companion)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "html"))
        .unwrap();
    assert_eq!(fs::read(&stored_html).unwrap(), html_bytes);
    let stored_name = stored_html.file_name().unwrap().to_string_lossy();
    assert!(output.contains(&format!("网页原件（随行文件 <code>{stored_name}</code>）")));
    assert!(!output.contains(&format!(".html.assets/{stored_name}\"")));
    let copied = fs::read_dir(&companion)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "gif"))
        .unwrap();
    assert_eq!(fs::read(&copied).unwrap(), bytes);
    let uri = format!(
        "%E6%97%A0%E7%BA%BF%20%23%20%E6%8A%A5%E5%91%8A.html.assets/{}",
        copied.file_name().unwrap().display()
    );
    assert!(output.contains(&format!("<img src=\"{uri}\" alt=\"本地图\"")));
    assert_eq!(output.matches("<img ").count(), 1);
    assert!(output.contains(&format!("<a download href=\"{uri}\">图像下载</a>")));
    assert_eq!(
        workspace.export_data(request.clone()).unwrap_err().code,
        "OUTPUT_EXISTS"
    );

    let without = temporary.path().join("无附件.html");
    let result = workspace
        .export_data(ExportRequest {
            path: without.clone(),
            scope: ExportScope {
                asset_bytes: false,
                ..request.scope.clone()
            },
            ..request
        })
        .unwrap();
    let compact = fs::read_to_string(&without).unwrap();
    assert!(result["attachment_directory"].is_null());
    assert!(!temporary.path().join("无附件.html.assets").exists());
    assert!(compact.contains(&format!("href=\"#attachment-{image}\"")));
    assert!(!compact.contains("<img "));
    assert_eq!(workspace.info().unwrap(), before);
}

#[test]
fn invalid_packages_and_outdated_plans_leave_the_workspace_unchanged() {
    use std::fs;
    use std::io::{Read, Write};
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("导入安全验收"), "安全验收").unwrap();
    let untouched = temporary.path().join("独立证明文件.txt");
    fs::write(&untouched, "原始字节").unwrap();
    let initial = workspace.info().unwrap();
    let inputs = [
        ("相对越界", vec!["content/../outside.md"]),
        ("盘符路径", vec!["C:/outside.md"]),
        (
            "规范化后重名",
            vec!["content/Readme.md", "content/README.md"],
        ),
    ];
    for (name, paths) in inputs {
        let file = temporary.path().join(format!("{name}.zip"));
        let mut package = ZipWriter::new(fs::File::create(&file).unwrap());
        for path in paths {
            package
                .start_file(path, SimpleFileOptions::default())
                .unwrap();
            package.write_all(b"Fixture").unwrap();
        }
        package.finish().unwrap();
        assert_eq!(
            workspace
                .inspect_package(&file, &PackageLimits::default())
                .unwrap_err()
                .code,
            "UNSAFE_PATH"
        );
    }
    let special = temporary.path().join("含逻辑链接.zip");
    let mut package = ZipWriter::new(fs::File::create(&special).unwrap());
    package
        .add_symlink(
            "content/reference.md",
            "target.md",
            SimpleFileOptions::default(),
        )
        .unwrap();
    package.finish().unwrap();
    assert_eq!(
        workspace
            .inspect_package(&special, &PackageLimits::default())
            .unwrap_err()
            .code,
        "UNSAFE_PATH"
    );

    let compressed = temporary.path().join("高压缩比测试.zip");
    let mut package = ZipWriter::new(fs::File::create(&compressed).unwrap());
    package
        .start_file(
            "content/sample.md",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
    for _ in 0..11 {
        std::io::copy(&mut std::io::repeat(b' ').take(1 << 20), &mut package).unwrap();
    }
    package.finish().unwrap();
    assert_eq!(
        workspace
            .inspect_package(
                &compressed,
                &PackageLimits {
                    compression_ratio: 2,
                    ..Default::default()
                }
            )
            .unwrap_err()
            .code,
        "PACKAGE_LIMIT_EXCEEDED"
    );

    let bad_json = temporary.path().join("无效清单");
    fs::create_dir(&bad_json).unwrap();
    fs::write(bad_json.join("manifest.json"), "{").unwrap();
    assert_eq!(
        workspace
            .inspect_package(&bad_json, &PackageLimits::default())
            .unwrap_err()
            .code,
        "INVALID_PACKAGE"
    );
    let bad_hash = temporary.path().join("无效散列交换包");
    let source = Workspace::create(temporary.path().join("干净来源"), "测试源区").unwrap();
    source
        .export_data(ExportRequest {
            path: bad_hash.clone(),
            format: ExportFormat::Directory,
            scope: ExportScope::default(),
            limits: PackageLimits::default(),
        })
        .unwrap();
    fs::write(bad_hash.join("records.json"), "{\"records\":[]}").unwrap();
    assert_eq!(
        workspace
            .inspect_package(&bad_hash, &PackageLimits::default())
            .unwrap_err()
            .code,
        "PACKAGE_HASH_MISMATCH"
    );
    assert_eq!(workspace.info().unwrap(), initial);
    assert_eq!(fs::read_to_string(untouched).unwrap(), "原始字节");

    let import: ImportRequest =
        serde_json::from_value(json!({"path":fixture("最小方向包示例")})).unwrap();
    let preview = workspace.preview_import(import.clone()).unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{"action":"create","kind":"category",
        "fields":{"role":"branch","title":"预览后的新改动"}}]}),
        )
        .unwrap();
    let after_edit = workspace.info().unwrap();
    assert_eq!(
        workspace
            .apply_import(
                Uuid::new_v4(),
                import.clone(),
                preview["plan"].as_str().unwrap().to_owned()
            )
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    assert_eq!(workspace.info().unwrap(), after_edit);
    assert_eq!(apply(&workspace, import)["changed"], true);
}

#[test]
fn resumes_an_import_with_the_same_package_in_a_different_location() {
    let tmp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(tmp.path().join("目标"), "调研").unwrap();
    let original = tmp.path().join("原始位置");
    let example = fixture("最小方向包示例");
    for entry in walkdir::WalkDir::new(&example) {
        let entry = entry.unwrap();
        let path = original.join(entry.path().strip_prefix(&example).unwrap());
        if entry.file_type().is_dir() {
            std::fs::create_dir(&path).unwrap();
        } else {
            std::fs::copy(entry.path(), &path).unwrap();
        }
    }
    let request = ImportRequest {
        path: original.clone(),
        ..Default::default()
    };
    let preview = workspace.preview_import(request.clone()).unwrap();
    let plan = preview["plan"].as_str().unwrap().to_owned();
    let operation = Uuid::new_v4();
    assert!(workspace.operation_status(operation).unwrap().is_none());

    let moved = tmp.path().join("新位置");
    std::fs::rename(original, &moved).unwrap();
    let result = workspace
        .apply_import(
            operation,
            ImportRequest {
                path: moved,
                ..request
            },
            plan,
        )
        .unwrap();
    assert_eq!(workspace.info().unwrap().topic_count, 1);
    assert_eq!(workspace.operation_status(operation).unwrap(), Some(result));
}

#[test]
fn imports_the_supplied_direction_example_under_a_chosen_parent_and_replays_it() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("样例导入");
    let workspace = Workspace::create(&root, "调研").unwrap();
    let parent = Uuid::from_u128(1);
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"create","kind":"category","id":parent,"fields":{"role":"branch","title":"密码学"}}
    ]})).unwrap();
    let request: ImportRequest = serde_json::from_value(json!({
        "path": fixture("最小方向包示例"), "target_parent_id": parent
    }))
    .unwrap();
    let preview = workspace.preview_import(request.clone()).unwrap();
    assert_eq!(preview["report"]["records"].as_array().unwrap().len(), 3);
    assert_eq!(workspace.info().unwrap().topic_count, 0);
    let operation = Uuid::new_v4();
    let token = preview["plan"].as_str().unwrap().to_owned();
    let result = workspace
        .apply_import(operation, request.clone(), token.clone())
        .unwrap();
    assert_eq!(
        workspace
            .apply_import(operation, request.clone(), token)
            .unwrap(),
        result
    );
    let direction = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Category),
            scope_id: Some(parent),
            ..Default::default()
        })
        .unwrap()
        .items
        .pop()
        .unwrap();
    let sections = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction.id),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(sections.len(), 1);
    let overview = sections
        .iter()
        .find(|section| section.fields["key"] == "overview")
        .unwrap();
    assert!(
        workspace
            .markdown(overview.id)
            .unwrap()
            .body
            .unwrap()
            .starts_with("# 方向概述")
    );
    assert_eq!(workspace.info().unwrap().topic_count, 1);
    let repeated = apply(&workspace, request);
    assert_eq!(repeated["changed"], false);
    assert_eq!(workspace.info().unwrap().topic_count, 1);
    let reopened = Workspace::open(&root).unwrap();
    let first_page = reopened
        .import_history(ImportHistoryQuery {
            limit: Some(1),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        first_page["items"][0]["operation_id"],
        repeated["operation_id"]
    );
    let next = Uuid::parse_str(first_page["next_cursor"].as_str().unwrap()).unwrap();
    let receipt = reopened
        .import_history(ImportHistoryQuery {
            before_operation: Some(next),
            limit: Some(1),
        })
        .unwrap();
    assert_eq!(receipt["next_cursor"], Value::Null);
    assert_eq!(receipt["items"][0]["operation_id"], json!(operation));
    assert_eq!(receipt["items"][0]["source_name"], "最小方向包示例");
    assert_eq!(receipt["items"][0]["target_parent_id"], json!(parent));
    let details = reopened.import_history_details(operation, 0).unwrap();
    assert_eq!(details["receipt"], receipt["items"][0]);
    assert_eq!(details["items"], result["data"]["report"]["records"]);
    assert_eq!(details["total"], 3);
    assert_eq!(details["changed"], true);
    assert_eq!(details["reverted"], Value::Null);
    let target = direction.id.to_string();
    assert_eq!(details["targets"][&target]["title"], direction.title());
    assert_eq!(
        details["targets"][&target]["path"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let location =
        research_core::dispatch(&reopened, "record location", json!({"id":direction.id})).unwrap();
    assert_eq!(location["path"], details["targets"][&target]["path"]);
    assert_eq!(location["archived"], false);

    let preview = reopened.preview_undo(operation).unwrap();
    let undo_id = Uuid::new_v4();
    reopened
        .apply_undo(
            undo_id,
            operation,
            preview["workspace_revision"].as_i64().unwrap(),
            true,
        )
        .unwrap();
    let after = Workspace::open(&root).unwrap();
    let details = after.import_history_details(operation, 0).unwrap();
    assert_eq!(details["reverted"]["operation_id"], json!(undo_id));
    assert_eq!(details["targets"][&target]["deleted"], true);
    assert_eq!(
        after.preview_undo(operation).unwrap_err().code,
        "BATCH_ALREADY_REVERTED"
    );
}

#[test]
fn local_export_history_survives_reopening_and_preserves_source_workspace() {
    let root = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(root.path().join("工作区"), "导出收据").unwrap();
    let other = Workspace::create(root.path().join("工作区乙"), "另一个工作区").unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"create","kind":"category","fields":{"title":"测试分类","role":"branch"}}
            ]}),
        )
        .unwrap();
    let identity = workspace.info().unwrap();
    let db = workspace.root().join("data/workspace.sqlite");
    let unchanged = std::fs::read(&db).unwrap();
    let history_file = root.path().join("应用配置/export-history.sqlite");
    let history = ExportHistory::new(history_file.clone());
    assert_eq!(
        history.list(identity.workspace_id, None, None).unwrap()["items"],
        json!([])
    );
    assert!(!history_file.exists());
    let result = |path, format| {
        workspace
            .export_data(ExportRequest {
                path: root.path().join(path),
                format,
                scope: Default::default(),
                limits: Default::default(),
            })
            .unwrap()
    };
    let json_report = result("清单.json", ExportFormat::Json);
    history.record(identity.workspace_id, &json_report).unwrap();
    let zip = result("科研包.zip", ExportFormat::Zip);
    history.record(identity.workspace_id, &zip).unwrap();
    let other_id = other.info().unwrap().workspace_id;
    history
        .record(
            other_id,
            &json!({"path":"other.ris","format":"ris","records":2}),
        )
        .unwrap();
    let history = ExportHistory::new(history_file);
    let first = history.list(identity.workspace_id, None, Some(1)).unwrap();
    let cursor = Uuid::parse_str(first["next_cursor"].as_str().unwrap()).unwrap();
    let second = history
        .list(identity.workspace_id, Some(cursor), Some(1))
        .unwrap();
    assert_eq!(first["items"][0]["package_id"], zip["package_id"]);
    assert_eq!(second["items"][0]["path"], json_report["path"]);
    assert_eq!(second["next_cursor"], Value::Null);
    assert_eq!(
        history.list(other_id, None, None).unwrap()["items"][0]["path"],
        "other.ris"
    );
    assert_eq!(std::fs::read(db).unwrap(), unchanged);
    assert_eq!(workspace.info().unwrap(), identity);
}

#[test]
fn restores_the_supplied_snapshot_with_its_evidence_and_explicit_current_score() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("完整方向");
    let workspace = Workspace::create(&path, "往返验证").unwrap();
    let request: ImportRequest = serde_json::from_value(json!({
        "path": fixture("方向快照往返示例"), "adopt_current_evaluation": true, "adopt_content_template": true
    })).unwrap();
    let result = apply(&workspace, request);
    assert_eq!(
        result["data"]["report"]["records"]
            .as_array()
            .unwrap()
            .len(),
        16
    );
    let direction = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Category),
            ..Default::default()
        })
        .unwrap()
        .items
        .pop()
        .unwrap();
    let current: Uuid =
        serde_json::from_value(direction.fields["current_evaluation_id"].clone()).unwrap();
    assert_eq!(
        workspace.evaluation_score(current).unwrap().score,
        Some(6.0)
    );
    let evaluations = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Evaluation),
            scope_id: Some(direction.id),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(evaluations.len(), 2);
    assert_eq!(
        workspace
            .list_records(RecordQuery {
                kind: Some(Kind::ReferenceEvidence),
                ..Default::default()
            })
            .unwrap()
            .items
            .len(),
        2
    );
    let attachments = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(attachments.len(), 1);
    let asset = workspace.attachment_info(attachments[0].id).unwrap();
    assert_eq!(asset.availability, "available");
    assert_eq!(asset.size_bytes, 43);
    let exported = temporary.path().join("另存资料.txt");
    workspace
        .export_attachment(attachments[0].id, &exported)
        .unwrap();
    assert_eq!(
        std::fs::read(exported).unwrap(),
        std::fs::read(fixture("方向快照往返示例").join("assets/example.txt")).unwrap()
    );
}

#[test]
fn exports_a_direction_to_zip_and_restores_its_current_score_and_shared_attachment() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("原始工作区"), "源工作区").unwrap();
    apply(&source, serde_json::from_value(json!({
        "path": fixture("方向快照往返示例"), "adopt_current_evaluation": true, "adopt_content_template": true,
    })).unwrap());
    let direction = source
        .list_records(RecordQuery {
            kind: Some(Kind::Category),
            ..Default::default()
        })
        .unwrap()
        .items
        .pop()
        .unwrap();
    let scope = ExportScope {
        roots: vec![direction.id],
        personal: true,
        ..Default::default()
    };
    let preview = source
        .preview_export(scope.clone(), PackageLimits::default())
        .unwrap();
    assert_eq!(preview["package_type"], "direction");
    assert_eq!(preview["records"], 16);
    let revision = source.info().unwrap().workspace_revision;
    let output = temporary.path().join("方向数据.zip");
    source
        .export_data(ExportRequest {
            path: output.clone(),
            scope,
            format: ExportFormat::Zip,
            limits: PackageLimits::default(),
        })
        .unwrap();
    assert_eq!(source.info().unwrap().workspace_revision, revision);

    let target = Workspace::create(temporary.path().join("接收工作区"), "目标工作区").unwrap();
    let report = apply(
        &target,
        serde_json::from_value(json!({
            "path":output,"adopt_current_evaluation":true,"adopt_content_template":true,
        }))
        .unwrap(),
    );
    assert_eq!(
        report["data"]["report"]["records"]
            .as_array()
            .unwrap()
            .len(),
        16
    );
    let restored = target.record(direction.id).unwrap();
    assert_eq!(
        restored.fields["content_template_id"],
        direction.fields["content_template_id"]
    );
    assert_eq!(restored.fields["content_template_version"], 2);
    let current: Uuid =
        serde_json::from_value(restored.fields["current_evaluation_id"].clone()).unwrap();
    assert_eq!(target.evaluation_score(current).unwrap().score, Some(6.0));
    let links = target
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            ..Default::default()
        })
        .unwrap()
        .items;
    let names: std::collections::HashSet<_> = links
        .iter()
        .filter_map(|link| {
            link.fields
                .get("display_name_override")
                .and_then(Value::as_str)
        })
        .collect();
    assert_eq!(
        names,
        std::collections::HashSet::from(["实验输入", "复现材料"])
    );
    let direction_link = links
        .iter()
        .find(|link| {
            link.fields
                .get("display_name_override")
                .and_then(Value::as_str)
                == Some("实验输入")
        })
        .unwrap();
    let section_link = links
        .iter()
        .find(|link| {
            link.fields
                .get("display_name_override")
                .and_then(Value::as_str)
                == Some("复现材料")
        })
        .unwrap();
    assert_eq!(direction_link.scope_id, Some(direction.id));
    assert_eq!(section_link.fields["from_type"], "section");
    assert_eq!(direction_link.fields["to_id"], section_link.fields["to_id"]);
    let id: Uuid = serde_json::from_value(direction_link.fields["to_id"].clone()).unwrap();
    let attachment = target.record(id).unwrap();
    let edit = |fields: Value| {
        let link = target.record(direction_link.id).unwrap();
        target.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"update","id":link.id,"expect_revision":link.revision,"fields":fields}]})).unwrap();
        target.record(link.id).unwrap()
    };
    assert_eq!(
        edit(json!({"note":"独立说明"})).fields["purpose"],
        "建立测试基线"
    );
    let cleared = edit(json!({"display_name_override":null}));
    assert!(cleared.fields["display_name_override"].is_null());
    assert_eq!(cleared.fields["purpose"], "建立测试基线");
    assert_eq!(target.record(section_link.id).unwrap(), *section_link);
    assert_eq!(target.record(id).unwrap(), attachment);
    let original = source
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            ..Default::default()
        })
        .unwrap()
        .items;
    for section in original {
        assert_eq!(
            target.markdown(section.id).unwrap().body,
            source.markdown(section.id).unwrap().body
        );
    }
    assert!(target.doctor().unwrap().healthy);
}

#[test]
fn partial_export_excludes_personal_text_and_asset_bytes_and_reports_limits() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("源"), "科研").unwrap();
    apply(
        &source,
        serde_json::from_value(json!({"path": fixture("方向快照往返示例")})).unwrap(),
    );
    let direction = source
        .list_records(RecordQuery {
            kind: Some(Kind::Category),
            ..Default::default()
        })
        .unwrap()
        .items
        .pop()
        .unwrap();
    source.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"section","fields":{"title":"仅私用","key":"custom_private","personal":true,"owner_type":"category","owner_id":direction.id},"body":"保密检查内容"}
    ]})).unwrap();
    let scope = ExportScope {
        roots: vec![direction.id],
        asset_bytes: false,
        evaluations: false,
        ..Default::default()
    };
    let output = temporary.path().join("选中范围");
    let rejected = source
        .export_data(ExportRequest {
            path: output.clone(),
            scope: scope.clone(),
            format: ExportFormat::Directory,
            limits: PackageLimits {
                entries: 3,
                ..Default::default()
            },
        })
        .unwrap_err();
    assert_eq!(rejected.code, "PACKAGE_LIMIT_EXCEEDED");
    assert!(!output.exists());
    let result = source
        .export_data(ExportRequest {
            path: output.clone(),
            scope,
            format: ExportFormat::Directory,
            limits: PackageLimits::default(),
        })
        .unwrap();
    assert_eq!(result["preview"]["includes_personal_notes"], false);
    assert!(!output.join("assets").exists());
    let files = std::fs::read_to_string(output.join("records.json")).unwrap();
    assert!(!files.contains("保密检查内容"));
    assert!(!files.contains("custom_private"));
    assert!(!files.contains("current_evaluation"));
    let inspected = source
        .inspect_package(&output, &PackageLimits::default())
        .unwrap();
    assert!(
        !inspected["manifest"]["omitted"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let local_note = source
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction.id),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["key"] == "custom_private")
        .unwrap();
    let attachment = source
        .list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let asset_before = source.attachment_info(attachment.id).unwrap();
    apply(
        &source,
        serde_json::from_value(json!({"path":output,"adopt_current_evaluation":true})).unwrap(),
    );
    assert_eq!(source.record(local_note.id).unwrap(), local_note);
    assert_eq!(
        source.markdown(local_note.id).unwrap().body.as_deref(),
        Some("保密检查内容")
    );
    assert_eq!(source.attachment_info(attachment.id).unwrap(), asset_before);
    assert_eq!(asset_before.availability, "available");
}

#[test]
fn partial_exchange_keeps_only_metadata_needed_by_body_links() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("source"), "链接依赖").unwrap();
    apply(
        &source,
        ImportRequest {
            path: fixture("方向快照往返示例"),
            ..Default::default()
        },
    );
    let first = |kind| {
        source
            .list_records(RecordQuery {
                kind: Some(kind),
                ..Default::default()
            })
            .unwrap()
            .items
            .remove(0)
    };
    let direction = first(Kind::Category);
    let reference = first(Kind::Reference);
    let attachment = first(Kind::Attachment);
    let unrelated = Uuid::new_v4();
    let section = source
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction.id),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let body = format!(
        "引用 [论文][paper]，附件 <attachment:{}>。\n\n[paper]: ref:{}",
        attachment.id, reference.id
    );
    source.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":reference.id,"expect_revision":reference.revision,
         "fields":{"abstract":"此摘要不随包导出"}},
        {"action":"update","id":section.id,"expect_revision":section.revision,
         "expect_body_hash":section.body_hash,"body":body},
        {"action":"create","id":unrelated,"kind":"reference","fields":{"title":"无关文献","type":"article"}}
    ]})).unwrap();

    let output = temporary.path().join("partial");
    let result = source
        .export_data(ExportRequest {
            path: output.clone(),
            format: ExportFormat::Directory,
            scope: ExportScope {
                roots: vec![direction.id],
                references: false,
                attachments: false,
                ..Default::default()
            },
            limits: Default::default(),
        })
        .unwrap();
    let omissions = result["preview"]["omitted"].as_array().unwrap();
    for id in [reference.id, attachment.id] {
        assert!(
            omissions
                .iter()
                .any(|item| item["object"]["id"] == json!(id)
                    && item["reason"] == "metadata_required_by_body")
        );
    }
    assert_eq!(result["preview"]["attachment_files"], 0);
    assert!(!output.join("assets").exists());
    let records = std::fs::read_to_string(output.join("records.json")).unwrap();
    assert!(!records.contains("此摘要不随包导出"));
    assert!(!records.contains(&unrelated.to_string()));

    let target = Workspace::create(temporary.path().join("target"), "接收").unwrap();
    apply(
        &target,
        ImportRequest {
            path: output,
            ..Default::default()
        },
    );
    assert_eq!(
        target.markdown(section.id).unwrap().body.as_deref(),
        Some(body.as_str())
    );
    assert_eq!(
        target.record(reference.id).unwrap().title(),
        reference.title()
    );
    assert_eq!(
        target.attachment_info(attachment.id).unwrap().availability,
        "pending"
    );
    let links = target
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(section.id),
            ..Default::default()
        })
        .unwrap()
        .items;
    for id in [reference.id, attachment.id] {
        assert!(links.iter().any(|link| link.fields["to_id"] == json!(id)));
    }
}

#[test]
fn selected_exchange_carries_dependencies_added_to_markdown_outside_the_app() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("source"), "外部正文").unwrap();
    let direction = Uuid::new_v4();
    let section = Uuid::new_v4();
    let reference = Uuid::new_v4();
    source.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"title":"方向","role":"direction"}},
        {"action":"create","kind":"section","id":section,"fields":{"title":"新板块","key":"external_notes",
          "owner_id":direction,"owner_type":"category"},"body":"初始正文"},
        {"action":"create","kind":"reference","id":reference,
          "fields":{"title":"外部编辑引用的文献","type":"article","abstract":"保留书目摘要"}}
    ]})).unwrap();
    let input = temporary.path().join("sample.txt");
    let file_bytes = "共享附件内容".as_bytes();
    std::fs::write(&input, file_bytes).unwrap();
    let uploaded = source
        .add_attachments(
            Uuid::new_v4(),
            AttachmentAdd {
                paths: vec![input],
                owner_id: None,
                expect_revision: None,
                folder_id: None,
            },
        )
        .unwrap();
    let attachment: Uuid =
        serde_json::from_value(uploaded["data"]["results"][0]["id"].clone()).unwrap();
    let body = format!("[说明](attachment:{attachment})，参阅 <ref:{reference}>。");
    let path = source.record(section).unwrap().body_path.unwrap();
    std::fs::write(source.root().join(path), &body).unwrap();
    source.register_external_markdown(section).unwrap();
    let citations = || RecordQuery {
        kind: Some(Kind::Relation),
        scope_id: Some(section),
        ..Default::default()
    };
    assert!(source.list_records(citations()).unwrap().items.is_empty());

    let output = temporary.path().join("direction");
    let result = source
        .export_data(ExportRequest {
            path: output.clone(),
            format: ExportFormat::Directory,
            scope: ExportScope {
                roots: vec![direction],
                ..Default::default()
            },
            limits: Default::default(),
        })
        .unwrap();
    assert_eq!(result["preview"]["attachment_files"], 1);
    let target = Workspace::create(temporary.path().join("target"), "接收").unwrap();
    apply(
        &target,
        ImportRequest {
            path: output,
            ..Default::default()
        },
    );
    assert_eq!(
        target.markdown(section).unwrap().body.as_deref(),
        Some(body.as_str())
    );
    assert_eq!(
        target.record(reference).unwrap().fields["abstract"],
        "保留书目摘要"
    );
    assert_eq!(target.list_records(citations()).unwrap().items.len(), 2);
    let restored_file = temporary.path().join("restored.txt");
    target
        .export_attachment(attachment, &restored_file)
        .unwrap();
    assert_eq!(std::fs::read(restored_file).unwrap(), file_bytes);
    assert!(source.list_records(citations()).unwrap().items.is_empty());
}

#[test]
fn snapshot_current_score_changes_only_for_an_explicit_adopted_selection() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("评分来源"), "评分迁移").unwrap();
    apply(&source, serde_json::from_value(json!({
        "path":fixture("方向快照往返示例"),"adopt_current_evaluation":true,"adopt_content_template":true
    })).unwrap());
    let direction = source
        .list_records(RecordQuery {
            kind: Some(Kind::Category),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    assert_eq!(source.content_progress(direction.id).unwrap()["ratio"], 0.5);
    let target = Workspace::create(temporary.path().join("评分接收"), "目标工作区").unwrap();
    let put = |name: &str, evaluations: bool, adopt: bool| {
        let path = temporary.path().join(format!("{name}.zip"));
        source
            .export_data(ExportRequest {
                path: path.clone(),
                format: ExportFormat::Zip,
                scope: ExportScope {
                    roots: vec![direction.id],
                    evaluations,
                    ..Default::default()
                },
                limits: PackageLimits::default(),
            })
            .unwrap();
        apply(
            &target,
            serde_json::from_value(
                json!({"path":path,"adopt_content_template":true,"adopt_current_evaluation":adopt}),
            )
            .unwrap(),
        );
    };
    put("初始快照", true, true);
    assert_eq!(
        target.content_progress(direction.id).unwrap(),
        source.content_progress(direction.id).unwrap()
    );
    let current = target.record(direction.id).unwrap().fields["current_evaluation_id"].clone();
    assert!(!current.is_null());
    source
        .select_evaluation(Uuid::new_v4(), direction.id, direction.revision, None)
        .unwrap();
    put("省略选择", false, true);
    assert_eq!(
        target.record(direction.id).unwrap().fields["current_evaluation_id"],
        current
    );
    put("不接受清空", true, false);
    assert_eq!(
        target.record(direction.id).unwrap().fields["current_evaluation_id"],
        current
    );
    put("接受清空", true, true);
    assert!(target.record(direction.id).unwrap().fields["current_evaluation_id"].is_null());
    assert_eq!(
        target
            .list_records(RecordQuery {
                kind: Some(Kind::Evaluation),
                scope_id: Some(direction.id),
                ..Default::default()
            })
            .unwrap()
            .items
            .len(),
        2
    );
    assert!(target.doctor().unwrap().healthy);
}

#[test]
fn evidence_edits_and_removal_do_not_affect_other_evidence_or_the_shared_reference() {
    let temporary = tempfile::tempdir().unwrap();
    let source = Workspace::create(temporary.path().join("证据源"), "证据测试").unwrap();
    apply(
        &source,
        serde_json::from_value(json!({"path":fixture("方向快照往返示例")})).unwrap(),
    );
    let list = |ws: &Workspace, kind: Kind| {
        ws.list_records(RecordQuery {
            kind: Some(kind),
            ..Default::default()
        })
        .unwrap()
        .items
    };
    let mut evidence = list(&source, Kind::ReferenceEvidence);
    evidence.sort_by_key(|item| item.fields["locator"]["page"].as_str().unwrap().to_owned());
    let reference = list(&source, Kind::Reference).remove(0);
    let parent = source.record(evidence[0].scope_id.unwrap()).unwrap();
    assert_eq!(evidence[1].scope_id, Some(parent.id));
    let direction = list(&source, Kind::Category).remove(0);
    let other_link = Uuid::new_v4();
    let other_evidence = Uuid::new_v4();
    source.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"relation","id":other_link,"fields":{"relation_type":"reference_link","from_id":direction.id,
            "from_type":"category","to_id":reference.id,"to_type":"reference"}},
        {"action":"create","kind":"reference_evidence","id":other_evidence,"fields":{"relation_id":other_link,
            "purpose":"另一个所有者的引用","note":"需独立保存"}},
        {"action":"update","id":evidence[0].id,"expect_revision":evidence[0].revision,"fields":{"note":"第 3 页编辑后"}},
        {"action":"update","id":evidence[1].id,"expect_revision":evidence[1].revision,"fields":{"note":"第 9 页编辑后"}}
    ]})).unwrap();
    let out = temporary.path().join("证据往返.zip");
    source
        .export_data(ExportRequest {
            path: out.clone(),
            format: ExportFormat::Zip,
            scope: ExportScope::default(),
            limits: PackageLimits::default(),
        })
        .unwrap();
    let target = Workspace::create(temporary.path().join("证据接收"), "证据目标").unwrap();
    let request: ImportRequest = serde_json::from_value(json!({"path":out})).unwrap();
    apply(&target, request.clone());
    for (index, page) in ["3", "9"].into_iter().enumerate() {
        let item = target.record(evidence[index].id).unwrap();
        assert_eq!(item.fields["locator"]["page"], page);
        assert_eq!(item.fields["note"], format!("第 {page} 页编辑后"));
        assert_eq!(item.fields["purpose"], evidence[index].fields["purpose"]);
    }
    assert_eq!(apply(&target, request)["changed"], false);
    let delete = |id| {
        let item = target.record(id).unwrap();
        let mut action = json!({"action":"delete","id":id,"expect_revision":item.revision});
        let preview = target
            .preview_batch(json!({"operations":[action]}))
            .unwrap();
        action["confirmed"] = json!(true);
        target.apply_batch(Uuid::new_v4(),json!({"expect_workspace_revision":preview["workspace_revision"],"operations":[action]})).unwrap();
    };
    delete(evidence[0].id);
    assert!(target.record(evidence[0].id).unwrap().deleted_at.is_some());
    assert!(target.record(evidence[1].id).unwrap().deleted_at.is_none());
    delete(parent.id);
    assert!(target.record(evidence[1].id).unwrap().deleted_at.is_some());
    assert!(target.record(other_evidence).unwrap().deleted_at.is_none());
    assert!(target.record(reference.id).unwrap().deleted_at.is_none());
    assert!(target.doctor().unwrap().healthy);
}

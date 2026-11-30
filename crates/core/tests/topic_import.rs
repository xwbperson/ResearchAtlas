use research_core::{
    Error, ImportRequest, Kind, RecordQuery, ReferenceChoice, Workspace, dispatch,
    dispatch_with_import_observer,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};
use uuid::Uuid;
use zip::{ZipWriter, write::SimpleFileOptions};

fn example() -> Value {
    serde_json::from_str(include_str!(
        "../../../docs/v0.1.4/examples/最小选题导入.json"
    ))
    .unwrap()
}

fn add_direction(workspace: &Workspace) -> Uuid {
    let direction = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"title":"接收方向","role":"direction"}}
    ]})).unwrap();
    direction
}

fn request(path: &Path, direction: Uuid) -> ImportRequest {
    ImportRequest {
        path: path.to_owned(),
        target_parent_id: Some(direction),
        topics_only: true,
        ..Default::default()
    }
}

fn apply(workspace: &Workspace, request: ImportRequest) -> Value {
    let preview = workspace.preview_import(request.clone()).unwrap();
    workspace
        .apply_import(
            Uuid::new_v4(),
            request,
            preview["plan"].as_str().unwrap().into(),
        )
        .unwrap()
}

#[test]
fn unclassified_topic_import_previews_and_commits_the_same_destination() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "未分类导入").unwrap();
    let path = temp.path().join("topic.json");
    fs::write(&path, serde_json::to_vec(&example()).unwrap()).unwrap();
    let request = ImportRequest {
        path,
        unclassified_kind: Some(Kind::Topic),
        ..Default::default()
    };
    let preview = workspace.preview_import(request.clone()).unwrap();
    assert_eq!(workspace.info().unwrap().workspace_revision, 0);
    assert!(
        workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Category),
                ..Default::default()
            })
            .unwrap()
            .items
            .is_empty()
    );
    let preview_changes = preview["report"]["additional_changes"].as_array().unwrap();
    let id_for = |title: &str| -> Uuid {
        Uuid::parse_str(
            preview_changes
                .iter()
                .find(|row| row["title"] == title)
                .unwrap()["id"]
                .as_str()
                .unwrap(),
        )
        .unwrap()
    };
    let root = id_for("未分类");
    let direction = id_for("待归类选题");
    let plan = preview["plan"].as_str().unwrap().to_owned();
    let operation = Uuid::new_v4();
    let result = workspace
        .apply_import(operation, request.clone(), plan.clone())
        .unwrap();
    assert_eq!(result["data"]["target_parent_id"], json!(direction));
    assert_eq!(workspace.record(direction).unwrap().scope_id, Some(root));
    let topic = result["data"]["report"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["record_key"] == "topic")
        .unwrap()["target"]["id"]
        .as_str()
        .unwrap();
    assert_eq!(
        workspace
            .record(Uuid::parse_str(topic).unwrap())
            .unwrap()
            .scope_id,
        Some(direction)
    );
    assert_eq!(
        workspace.apply_import(operation, request, plan).unwrap(),
        result
    );
}

#[test]
fn unclassified_import_rejects_wrong_roots_and_stale_plans_without_creating_a_destination() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "未分类冲突").unwrap();
    let path = temp.path().join("topic.json");
    fs::write(&path, serde_json::to_vec(&example()).unwrap()).unwrap();
    let request = ImportRequest {
        path,
        unclassified_kind: Some(Kind::Topic),
        ..Default::default()
    };
    let wrong_kind = ImportRequest {
        unclassified_kind: Some(Kind::Category),
        ..request.clone()
    };
    assert_eq!(
        workspace.preview_import(wrong_kind).unwrap_err().code,
        "INVALID_TARGET"
    );
    assert_eq!(workspace.info().unwrap().workspace_revision, 0);
    let preview = workspace.preview_import(request.clone()).unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"create","kind":"category","fields":{"title":"其他分类","role":"branch"}}
            ]}),
        )
        .unwrap();
    assert_eq!(
        workspace
            .apply_import(
                Uuid::new_v4(),
                request,
                preview["plan"].as_str().unwrap().into()
            )
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    let categories = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Category),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(categories.len(), 1);
    assert_eq!(categories[0].title(), "其他分类");
}

#[test]
fn unclassified_import_maps_an_external_direction_root() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "未分类映射").unwrap();
    let external = Uuid::new_v4();
    let mut package = example();
    package["manifest"]["package_type"] = json!("direction");
    package["manifest"]["roots"] = json!([{"id":external}]);
    package["records"][0]["fields"]["direction"] = json!({"id":external});
    let path = temp.path().join("external.json");
    fs::write(&path, serde_json::to_vec(&package).unwrap()).unwrap();
    let unclassified = ImportRequest {
        path: path.clone(),
        unclassified_kind: Some(Kind::Topic),
        ..Default::default()
    };
    let result = apply(&workspace, unclassified.clone());
    let direction = Uuid::parse_str(result["data"]["target_parent_id"].as_str().unwrap()).unwrap();
    assert_eq!(workspace.record(direction).unwrap().title(), "待归类选题");
    assert_eq!(workspace.info().unwrap().topic_count, 1);

    let other = add_direction(&workspace);
    let mut remount = ImportRequest {
        path: path.clone(),
        ..Default::default()
    };
    remount.external_map.insert(external, other);
    assert_eq!(
        workspace.preview_import(remount).unwrap_err().code,
        "IMPORT_MAPPING_CONFLICT"
    );

    let another = Workspace::create(temp.path().join("another"), "原有位置").unwrap();
    let existing = add_direction(&another);
    let mut first = ImportRequest {
        path,
        ..Default::default()
    };
    first.external_map.insert(external, existing);
    apply(&another, first);
    let revision = another.info().unwrap().workspace_revision;
    assert_eq!(
        another.preview_import(unclassified).unwrap_err().code,
        "IMPORT_MAPPING_CONFLICT"
    );
    assert_eq!(another.info().unwrap().workspace_revision, revision);
    let categories = another
        .list_records(RecordQuery {
            kind: Some(Kind::Category),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(categories.len(), 1);
    assert_eq!(categories[0].id, existing);
}

fn duplicate_paper_package(
    path: &Path,
    first: Value,
    second: Value,
    first_pdf: &[u8],
    second_pdf: &[u8],
    extension: &str,
) {
    let path_a = format!("assets/a.{extension}");
    let path_b = format!("assets/b.{extension}");
    let package = json!({
        "manifest": {"format":"research-topic-package", "schema_version":"1.0",
            "package_id":Uuid::new_v4(), "package_type":"selection", "title":"多选题文献",
            "created_at":"2026-11-29T00:00:00Z", "source":{"kind":"ai"},
            "roots":[{"local":"topic_a"},{"local":"topic_b"}], "records_file":"records.json"},
        "records": [
            {"record_key":"topic_a","kind":"topic","op":"create","fields":{"title":"选题 A"}},
            {"record_key":"topic_b","kind":"topic","op":"create","fields":{"title":"选题 B"}},
            {"record_key":"paper_a","kind":"reference","op":"create","fields":first},
            {"record_key":"paper_b","kind":"reference","op":"create","fields":second},
            {"record_key":"file_b","kind":"attachment","op":"create","fields":{"display_name":format!("改名.{extension}"),"asset_file":path_b}},
            {"record_key":"file_a","kind":"attachment","op":"create","fields":{"display_name":format!("原文.{extension}"),"asset_file":path_a}},
            {"record_key":"cite_a","kind":"relation","op":"create","fields":{"relation_type":"reference_link","from":{"local":"topic_a"},"from_type":"topic","to":{"local":"paper_a"},"to_type":"reference"}},
            {"record_key":"cite_b","kind":"relation","op":"create","fields":{"relation_type":"reference_link","from":{"local":"topic_b"},"from_type":"topic","to":{"local":"paper_b"},"to_type":"reference"}},
            {"record_key":"pdf_a","kind":"relation","op":"create","fields":{"relation_type":"attachment_link","from":{"local":"paper_a"},"from_type":"reference","to":{"local":"file_a"},"to_type":"attachment"}},
            {"record_key":"pdf_b","kind":"relation","op":"create","fields":{"relation_type":"attachment_link","from":{"local":"paper_b"},"from_type":"reference","to":{"local":"file_b"},"to_type":"attachment"}}
        ]
    });
    let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
    zip.start_file("package.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(&package).unwrap())
        .unwrap();
    for (name, bytes) in [(&path_a, first_pdf), (&path_b, second_pdf)] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn duplicate_papers_inside_topic_package_preserve_both_topic_links() {
    let temp = tempfile::tempdir().unwrap();
    let pdf = b"%PDF-1.4\n% same bytes under different names\n%%EOF\n";
    let first = json!({"title":"原始题名","type":"article","doi":"10.0000/same"});
    let second = json!({"title":"不同题名","type":"article","doi":"10.0000/same"});
    let archive = temp.path().join("多选题.zip");
    duplicate_paper_package(&archive, first.clone(), second, pdf, pdf, "pdf");
    let ws = Workspace::create(temp.path().join("科研"), "包内去重").unwrap();
    let target = add_direction(&ws);
    let mut options = request(&archive, target);
    let conflict = ws.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    assert_eq!(conflict.details["conflicts"][0]["record_key"], "paper_b");
    assert_eq!(
        conflict.details["conflicts"][0]["package_candidates"][0]["record_key"],
        "paper_a"
    );
    options.reference_choices.insert(
        "paper_b".into(),
        ReferenceChoice::ReusePackage {
            record_key: "paper_a".into(),
            keep_incoming_pdfs: true,
        },
    );
    apply(&ws, options.clone());
    assert_eq!(ws.info().unwrap().topic_count, 2);
    assert_eq!(ws.info().unwrap().reference_count, 1);
    let reference = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    assert_eq!(reference.fields["title"], first["title"]);
    let links: Vec<_> = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .filter(|link| link.fields["relation_type"] == "reference_link")
        .collect();
    assert_eq!(links.len(), 2);
    assert!(
        links
            .iter()
            .all(|link| link.fields["to_id"] == json!(reference.id))
    );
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
    apply(&ws, options);
    assert_eq!(ws.info().unwrap().reference_count, 1);
}

#[test]
fn import_review_checks_the_selected_package_and_workspace_revision() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("工作区"), "导入基线").unwrap();
    let direction = add_direction(&workspace);
    let archive = temp.path().join("选题.zip");
    let pdf = b"%PDF-1.4\n% synthetic\n%%EOF\n";
    let first = json!({"title":"原文献","type":"article","doi":"10.1234/paper"});
    let second = json!({"title":"不同题名","type":"article","doi":"10.1234/paper"});
    duplicate_paper_package(&archive, first.clone(), second.clone(), pdf, pdf, "pdf");
    let original = fs::read(&archive).unwrap();
    let mut options = request(&archive, direction);
    let inspected = workspace
        .inspect_package(&archive, &options.limits)
        .unwrap();
    let fingerprint = inspected["fingerprint"].as_str().unwrap().to_owned();
    options.expected_package_fingerprint = Some(fingerprint.clone());
    let conflict = workspace.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    assert_eq!(conflict.details["package_fingerprint"], fingerprint);
    options.reviewed_reference_revision = conflict.details["workspace_revision"].as_i64();
    options.reference_choices.insert(
        "paper_b".into(),
        ReferenceChoice::ReusePackage {
            record_key: "paper_a".into(),
            keep_incoming_pdfs: true,
        },
    );

    let before = workspace.info().unwrap();
    duplicate_paper_package(
        &archive,
        first,
        json!({"title":"替换的文献","type":"article","doi":"10.1234/paper"}),
        pdf,
        pdf,
        "pdf",
    );
    assert_eq!(
        workspace.preview_import(options.clone()).unwrap_err().code,
        "SOURCE_CHANGED"
    );
    assert_eq!(
        dispatch(
            &workspace,
            "import preview",
            serde_json::to_value(&options).unwrap()
        )
        .unwrap_err()
        .code,
        "SOURCE_CHANGED"
    );
    assert_eq!(workspace.info().unwrap(), before);
    fs::write(&archive, &original).unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"create","kind":"resource","id":Uuid::new_v4(),
                "fields":{"title":"同时进行的修改","type":"dataset"}
            }]}),
        )
        .unwrap();
    assert_eq!(
        workspace.preview_import(options.clone()).unwrap_err().code,
        "PLAN_STALE"
    );
    options.reference_choices.clear();
    options.reviewed_reference_revision = None;
    let conflict = workspace.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    options.reviewed_reference_revision = conflict.details["workspace_revision"].as_i64();
    options.reference_choices.insert(
        "paper_b".into(),
        ReferenceChoice::ReusePackage {
            record_key: "paper_a".into(),
            keep_incoming_pdfs: true,
        },
    );
    let preview = workspace.preview_import(options.clone()).unwrap();
    let plan = preview["plan"].as_str().unwrap().to_owned();
    let operation = Uuid::new_v4();
    duplicate_paper_package(
        &archive,
        json!({"title":"变更一","type":"article","doi":"10.1234/paper"}),
        second,
        pdf,
        pdf,
        "pdf",
    );
    assert_eq!(
        workspace
            .apply_import(operation, options.clone(), plan.clone())
            .unwrap_err()
            .code,
        "SOURCE_CHANGED"
    );
    assert_eq!(workspace.info().unwrap().topic_count, 0);
    fs::write(&archive, &original).unwrap();
    workspace.apply_import(operation, options, plan).unwrap();
    assert_eq!(workspace.info().unwrap().topic_count, 2);
    assert_eq!(workspace.info().unwrap().reference_count, 1);
}

#[test]
fn duplicate_package_papers_allow_separate_or_selecting_attachment_versions() {
    let temp = tempfile::tempdir().unwrap();
    let first_pdf = b"%PDF-1.4\n% version A\n%%EOF\n";
    let second_pdf = b"%PDF-1.4\n% version B\n%%EOF\n";
    let first = json!({"title":"同一论文","type":"article","doi":"10.0000/same"});
    let second = json!({"title":"同一论文（修订版）","type":"article","doi":"10.0000/same"});
    let archive = temp.path().join("两种版本.zip");
    duplicate_paper_package(&archive, first, second, first_pdf, second_pdf, "pdf");
    for (name, choice, expected_references, expected_files) in [
        (
            "仅保留候选附件",
            ReferenceChoice::ReusePackage {
                record_key: "paper_a".into(),
                keep_incoming_pdfs: false,
            },
            1,
            1,
        ),
        (
            "保留两个附件",
            ReferenceChoice::ReusePackage {
                record_key: "paper_a".into(),
                keep_incoming_pdfs: true,
            },
            1,
            2,
        ),
        ("独立文献", ReferenceChoice::Separate, 2, 2),
    ] {
        let ws = Workspace::create(temp.path().join(name), name).unwrap();
        let target = add_direction(&ws);
        let mut options = request(&archive, target);
        assert_eq!(
            ws.preview_import(options.clone()).unwrap_err().code,
            "REFERENCE_REVIEW_REQUIRED"
        );
        options.reference_choices.insert("paper_b".into(), choice);
        apply(&ws, options);
        assert_eq!(ws.info().unwrap().reference_count, expected_references);
        assert_eq!(
            ws.list_records(RecordQuery {
                kind: Some(Kind::Attachment),
                ..Default::default()
            })
            .unwrap()
            .items
            .len(),
            expected_files
        );
        assert_eq!(ws.info().unwrap().topic_count, 2);
    }
}

#[test]
fn equivalent_package_papers_are_reused_even_if_the_attachment_order_is_reversed() {
    let temp = tempfile::tempdir().unwrap();
    let pdf = b"%PDF-1.4\n% unchanged paper\n%%EOF\n";
    let fields = json!({"title":"同一条书目","type":"article","doi":"10.0000/same",
        "url":"HTTPS://Example.COM:443/Paper","abstract":"第一段\n  第二段"});
    let mut equivalent = fields.clone();
    equivalent["url"] = json!("https://example.com/Paper");
    equivalent["abstract"] = json!("第一段 第二段");
    let archive = temp.path().join("自动复用.zip");
    duplicate_paper_package(&archive, fields, equivalent, pdf, pdf, "pdf");
    let ws = Workspace::create(temp.path().join("科研"), "自动复用").unwrap();
    let target = add_direction(&ws);
    apply(&ws, request(&archive, target));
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
    let links = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(
        links
            .iter()
            .filter(|link| link.fields["relation_type"] == "reference_link")
            .count(),
        2
    );
}

#[test]
fn papers_without_shared_identifiers_or_bytes_are_reviewed_on_matching_citations() {
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("科研"), "包内候选").unwrap();
    let target = add_direction(&ws);
    let first_pdf = b"%PDF-1.4\n% version A\n%%EOF\n";
    let second_pdf = b"%PDF-1.4\n% version B\n%%EOF\n";
    for (name, first, second, difference) in [
        (
            "网址.zip",
            json!({"title":"版本 A","type":"article","url":"HTTPS://Example.COM:443/Paper"}),
            json!({"title":"版本 B","type":"article","url":"https://example.com/Paper"}),
            "title",
        ),
        (
            "题名及作者.zip",
            json!({"title":"同一题名","type":"article","authors":["作者"],"year":2024}),
            json!({"title":"同一题名","type":"article","authors":["作者"],"year":2025}),
            "year",
        ),
    ] {
        let archive = temp.path().join(name);
        duplicate_paper_package(&archive, first, second, first_pdf, second_pdf, "pdf");
        let error = ws.preview_import(request(&archive, target)).unwrap_err();
        assert_eq!(error.code, "REFERENCE_REVIEW_REQUIRED");
        let candidate = &error.details["conflicts"][0]["package_candidates"][0];
        assert_eq!(candidate["record_key"], "paper_a");
        assert_eq!(candidate["pdf_differs"], true);
        assert_eq!(candidate["differences"], json!([difference]));
    }
    assert_eq!(ws.info().unwrap().reference_count, 0);
}

#[test]
fn matching_non_pdf_attachments_also_trigger_package_review() {
    let temp = tempfile::tempdir().unwrap();
    let bytes = b"the same reference attachment with two names";
    let first = json!({"title":"资料一","type":"report","authors":["Author"],"year":2024});
    let second = json!({"title":"资料二","type":"report","authors":["Author"],"year":2024});
    let archive = temp.path().join("相同附件.zip");
    duplicate_paper_package(&archive, first, second, bytes, bytes, "txt");
    let ws = Workspace::create(temp.path().join("科研"), "附件去重").unwrap();
    let target = add_direction(&ws);
    let mut options = request(&archive, target);
    assert_eq!(
        ws.preview_import(options.clone()).unwrap_err().code,
        "REFERENCE_REVIEW_REQUIRED"
    );
    options.reference_choices.insert(
        "paper_b".into(),
        ReferenceChoice::ReusePackage {
            record_key: "paper_a".into(),
            keep_incoming_pdfs: true,
        },
    );
    apply(&ws, options);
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
fn observed_import_reports_progress_and_cancels_before_committing() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "导入进度").unwrap();
    let direction = add_direction(&workspace);
    let path = temp.path().join("topic.json");
    fs::write(&path, serde_json::to_vec(&example()).unwrap()).unwrap();
    let options = request(&path, direction);
    let initial_revision = workspace.info().unwrap().workspace_revision;
    let preview = workspace.preview_import(options.clone()).unwrap();

    for stop_at in ["records", "history", "committing"] {
        let operation = Uuid::new_v4();
        let mut payload = serde_json::to_value(&options).unwrap();
        payload["operation_id"] = json!(operation);
        payload["plan"] = preview["plan"].clone();
        let observed = std::sync::Mutex::new(Vec::new());
        let observer = |progress: research_core::ImportProgress| {
            observed.lock().unwrap().push(progress);
            if progress.stage == stop_at && (stop_at == "committing" || progress.processed >= 1) {
                return Err(Error::new("IMPORT_CANCELLED", "cancelled by user"));
            }
            Ok(())
        };
        let error = dispatch_with_import_observer(&workspace, "import apply", payload, &observer)
            .unwrap_err();
        assert_eq!(error.code, "IMPORT_CANCELLED");
        assert!(
            observed
                .lock()
                .unwrap()
                .iter()
                .any(|item| item.stage == stop_at)
        );
        assert_eq!(
            workspace.info().unwrap().workspace_revision,
            initial_revision
        );
        assert_eq!(workspace.info().unwrap().topic_count, 0);
        assert!(workspace.operation_status(operation).unwrap().is_none());
    }

    let mut payload = serde_json::to_value(&options).unwrap();
    payload["operation_id"] = json!(Uuid::new_v4());
    payload["plan"] = preview["plan"].clone();
    let observed = std::sync::Mutex::new(Vec::new());
    let observer = |progress: research_core::ImportProgress| {
        observed.lock().unwrap().push(progress);
        Ok(())
    };
    dispatch_with_import_observer(&workspace, "import apply", payload, &observer).unwrap();
    let observed = observed.lock().unwrap();
    assert!(
        observed
            .iter()
            .any(|item| item.stage == "records" && item.processed == item.total && item.total > 0)
    );
    assert_eq!(observed.last().unwrap().stage, "committing");
    assert_eq!(workspace.info().unwrap().topic_count, 1);
}

#[test]
fn package_reading_can_be_cancelled_without_leaving_staged_files() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "读取进度").unwrap();
    let archive = temp.path().join("topic.zip");
    let mut zip = ZipWriter::new(fs::File::create(&archive).unwrap());
    zip.start_file("package.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(&example()).unwrap())
        .unwrap();
    zip.finish().unwrap();
    let cache = workspace.root().join(".workspace/cache");
    let before = fs::read_dir(&cache).unwrap().count();
    let observer = |event: research_core::ImportProgress| {
        if event.stage == "unpacking" && event.processed > 0 {
            return Err(Error::new("IMPORT_CANCELLED", "cancelled by user"));
        }
        Ok(())
    };
    let error = dispatch_with_import_observer(
        &workspace,
        "import inspect",
        json!({"path":archive}),
        &observer,
    )
    .unwrap_err();
    assert_eq!(error.code, "IMPORT_CANCELLED");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), before);
    assert_eq!(workspace.info().unwrap().topic_count, 0);

    let directory = temp.path().join("directory");
    fs::create_dir(&directory).unwrap();
    let mut large = example();
    large["records"][0]["fields"]["summary"] = json!("x".repeat(300_000));
    fs::write(
        directory.join("package.json"),
        serde_json::to_vec(&large).unwrap(),
    )
    .unwrap();
    let checkpoints = std::sync::atomic::AtomicUsize::new(0);
    let observer = |event: research_core::ImportProgress| {
        if event.stage == "checking_files"
            && checkpoints.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 3
        {
            return Err(Error::new("IMPORT_CANCELLED", "cancelled by user"));
        }
        Ok(())
    };
    let error = dispatch_with_import_observer(
        &workspace,
        "import inspect",
        json!({"path":directory}),
        &observer,
    )
    .unwrap_err();
    assert_eq!(error.code, "IMPORT_CANCELLED");
    assert_eq!(workspace.info().unwrap().topic_count, 0);
}

#[test]
fn a_directory_package_changed_after_hashing_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "读取一致性").unwrap();
    let directory = temp.path().join("directory");
    fs::create_dir(&directory).unwrap();
    let path = directory.join("package.json");
    let mut source = example();
    source["manifest"]["title"] = json!("原始标题");
    fs::write(&path, serde_json::to_vec(&source).unwrap()).unwrap();
    source["manifest"]["title"] = json!("修改标题");
    let replacement = serde_json::to_vec(&source).unwrap();
    let changed = std::sync::atomic::AtomicBool::new(false);
    let observer = |event: research_core::ImportProgress| {
        if event.stage == "reading_json"
            && event.processed == 0
            && !changed.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            fs::write(&path, &replacement).unwrap();
        }
        Ok(())
    };
    let error = dispatch_with_import_observer(
        &workspace,
        "import inspect",
        json!({"path":directory}),
        &observer,
    )
    .unwrap_err();
    assert_eq!(error.code, "PACKAGE_CHANGED");
    assert_eq!(workspace.info().unwrap().topic_count, 0);
}

#[test]
fn json_and_zip_import_topics_and_reuse_a_reference_with_its_pdf() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("科研"), "导入验收").unwrap();
    let direction = add_direction(&workspace);
    let plain = temp.path().join("选题.json");
    let mut document = example();
    fs::write(&plain, serde_json::to_vec(&document).unwrap()).unwrap();
    let inspected = workspace
        .inspect_package(&plain, &Default::default())
        .unwrap();
    assert_eq!(inspected["supports_topic_import"], true);
    let first = apply(&workspace, request(&plain, direction));
    assert!(
        first["data"]["report"]["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "section" && row["action"] == "create")
    );
    let first_topic = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Topic),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let overview = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(first_topic.id),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|record| record.fields["key"] == "overview")
        .unwrap();
    assert!(
        workspace
            .markdown(overview.id)
            .unwrap()
            .body
            .unwrap()
            .contains("竞争窗口")
    );
    let reference = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);

    let pdf = b"%PDF-1.4\n% ResearchAtlas synthetic attachment bytes\n%%EOF\n";
    let hash = format!("{:x}", Sha256::digest(pdf));
    document["manifest"]["package_id"] = json!(Uuid::new_v4());
    document["records"][0]["fields"]["title"] = json!("同一方向的第二个选题");
    document["records"][2]["fields"]["doi"] =
        json!("https://doi.org/10.0000/ResearchAtlas.Topic-Example");
    document["records"][2]["fields"]["title"] = json!("同 DOI 的来源标题");
    document["records"].as_array_mut().unwrap().extend([
        json!({"record_key":"pdf","kind":"attachment","op":"create",
            "fields":{"display_name":"合成参考文献.pdf","sha256":hash,"size_bytes":pdf.len(),"extension":"pdf","asset_file":"assets/paper.pdf"}}),
        json!({"record_key":"paper_pdf","kind":"relation","op":"create",
            "fields":{"relation_type":"attachment_link","from":{"local":"paper"},"from_type":"reference","to":{"local":"pdf"},"to_type":"attachment"}}),
    ]);
    let archive = temp.path().join("带论文的选题.zip");
    let mut zip = ZipWriter::new(fs::File::create(&archive).unwrap());
    zip.start_file("package.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(&document).unwrap())
        .unwrap();
    zip.start_file("assets/paper.pdf", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(pdf).unwrap();
    zip.finish().unwrap();
    let mut request = request(&archive, direction);
    let conflict = workspace.preview_import(request.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    assert_eq!(
        conflict.details["conflicts"][0]["candidates"][0]["id"],
        json!(reference.id)
    );
    assert_eq!(workspace.info().unwrap().topic_count, 1);
    request.reference_choices.insert(
        "paper".into(),
        ReferenceChoice::Reuse {
            id: reference.id,
            keep_incoming_pdfs: true,
        },
    );
    let result = apply(&workspace, request);
    let report = result["data"]["report"]["records"].as_array().unwrap();
    assert!(
        report
            .iter()
            .any(|row| row["record_key"] == "paper" && row["action"] == "reuse")
    );
    assert_eq!(workspace.info().unwrap().topic_count, 2);
    assert_eq!(workspace.info().unwrap().reference_count, 1);
    assert_eq!(
        workspace.record(reference.id).unwrap().title(),
        reference.title()
    );

    let materials = dispatch(
        &workspace,
        "relation materials",
        json!({
            "owner_id":direction,"to_types":["reference"]
        }),
    )
    .unwrap();
    let links = materials["items"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    assert!(
        links
            .iter()
            .all(|link| link["to"]["id"] == json!(reference.id))
    );
    assert_ne!(links[0]["owner"]["id"], links[1]["owner"]["id"]);

    let catalogue = |source, include_related| {
        dispatch(
            &workspace,
            "reference catalogue",
            json!({"owner_id":direction,"include_related":include_related,"source":source,"limit":1}),
        )
        .unwrap()
    };
    let imported = catalogue("import", true);
    assert_eq!(imported["items"][0]["id"], json!(reference.id));
    assert!(imported["next_cursor"].is_null());
    assert_eq!(catalogue("manual", true)["items"], json!([]));
    assert_eq!(catalogue("import", false)["items"], json!([]));

    let attachment = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let info = workspace.attachment_info(attachment.id).unwrap();
    assert_eq!(info.availability, "available");
    assert_eq!(
        fs::read(workspace.root().join(info.relative_path)).unwrap(),
        pdf
    );
    let reference_assets = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(reference.id),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert!(
        reference_assets
            .iter()
            .any(|link| link.fields["to_id"] == json!(attachment.id))
    );
    assert!(workspace.doctor().unwrap().healthy);
}

fn paper_zip(path: &Path, topic: &str, fields: Value, name: &str, pdf: &[u8], sha: Option<&str>) {
    let mut document = example();
    document["manifest"]["package_id"] = json!(Uuid::new_v4());
    document["records"][0]["fields"]["title"] = json!(topic);
    document["records"][2]["fields"] = fields;
    document["records"][3]["id"] = json!(Uuid::from_u128(103));
    let asset_file = format!("assets/{name}");
    let mut attachment = json!({"display_name":name,"asset_file":asset_file});
    if let Some(sha) = sha {
        attachment["sha256"] = json!(sha);
    }
    document["records"].as_array_mut().unwrap().extend([
        json!({"record_key":"pdf","kind":"attachment","op":"create","id":Uuid::from_u128(101),"fields":attachment}),
        json!({"record_key":"paper_pdf","kind":"relation","op":"create","id":Uuid::from_u128(102),"fields":{
            "relation_type":"attachment_link","from":{"local":"paper"},"from_type":"reference",
            "to":{"local":"pdf"},"to_type":"attachment"}}),
    ]);
    let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
    zip.start_file("package.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(&document).unwrap())
        .unwrap();
    zip.start_file(asset_file, SimpleFileOptions::default())
        .unwrap();
    zip.write_all(pdf).unwrap();
    zip.finish().unwrap();
}

#[test]
fn reusing_a_reference_without_pdf_can_exclude_or_include_the_incoming_file() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "复用无附件文献").unwrap();
    let direction = add_direction(&workspace);
    let paper = Uuid::new_v4();
    let doi = "10.1234/optional-pdf";
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"reference","id":paper,"fields":{"title":"本地文献题名","type":"article","doi":doi}}
    ]})).unwrap();
    let metadata = json!({"title":"来源文献题名","type":"article","doi":doi});
    let pdf = b"%PDF-1.4\n% incoming attachment\n%%EOF\n";

    for (index, keep_incoming_pdfs) in [false, true].into_iter().enumerate() {
        let source = temp.path().join(format!("paper-{index}.zip"));
        paper_zip(
            &source,
            &format!("引用选题 {index}"),
            metadata.clone(),
            "paper.pdf",
            pdf,
            None,
        );
        let mut request = request(&source, direction);
        let conflict = workspace.preview_import(request.clone()).unwrap_err();
        assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
        let candidate = &conflict.details["conflicts"][0]["candidates"][0];
        assert_eq!(candidate["id"], json!(paper));
        assert_eq!(candidate["pdfs"], json!([]));
        assert_eq!(candidate["adds_incoming_files"], true);
        request.reference_choices.insert(
            "paper".into(),
            ReferenceChoice::Reuse {
                id: paper,
                keep_incoming_pdfs,
            },
        );
        let result = apply(&workspace, request);
        assert_eq!(workspace.info().unwrap().reference_count, 1);
        assert_eq!(workspace.record(paper).unwrap().title(), "本地文献题名");
        assert!(
            result["data"]["report"]["records"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["record_key"] == "paper" && row["target"]["id"] == json!(paper))
        );
        let attachments = workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Attachment),
                ..Default::default()
            })
            .unwrap()
            .items;
        assert_eq!(attachments.len(), usize::from(keep_incoming_pdfs));
        if let Some(attachment) = attachments.first() {
            let info = workspace.attachment_info(attachment.id).unwrap();
            assert_eq!(
                fs::read(workspace.root().join(info.relative_path)).unwrap(),
                pdf
            );
        }
    }
    assert_eq!(workspace.info().unwrap().topic_count, 2);
    assert!(workspace.doctor().unwrap().healthy);
}

#[test]
fn papers_without_doi_match_by_bytes_and_pdf_version_choices_are_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "文献冲突验收").unwrap();
    let direction = add_direction(&workspace);
    let metadata =
        json!({"title":"无 DOI 的论文","type":"article","authors":["示例作者"],"year":2024});
    let pdf = b"%PDF-1.4\n% synthetic version one\n%%EOF\n";
    let newer_pdf = b"%PDF-1.4\n% synthetic version two\n%%EOF\n";
    let original = temp.path().join("original.zip");
    paper_zip(
        &original,
        "第一个选题",
        metadata.clone(),
        "paper.pdf",
        pdf,
        None,
    );
    apply(&workspace, request(&original, direction));
    let reference = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let attachments = || {
        workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Attachment),
                ..Default::default()
            })
            .unwrap()
            .items
    };
    let renamed = temp.path().join("renamed.zip");
    paper_zip(
        &renamed,
        "第二个选题",
        metadata.clone(),
        "different-name.pdf",
        pdf,
        None,
    );
    apply(&workspace, request(&renamed, direction));
    assert_eq!(workspace.info().unwrap().reference_count, 1);
    assert_eq!(attachments().len(), 1);
    assert_eq!(
        attachments()[0].fields["sha256"],
        format!("{:x}", Sha256::digest(pdf))
    );

    for (index, keep_incoming_pdfs) in [false, true].into_iter().enumerate() {
        let source = temp.path().join(format!("version-{index}.zip"));
        paper_zip(
            &source,
            &format!("版本选题 {index}"),
            metadata.clone(),
            "version-two.pdf",
            newer_pdf,
            None,
        );
        let mut request = request(&source, direction);
        let conflict = workspace.preview_import(request.clone()).unwrap_err();
        assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
        assert_eq!(
            conflict.details["conflicts"][0]["candidates"][0]["pdf_differs"],
            true
        );
        request.reference_choices.insert(
            "paper".into(),
            ReferenceChoice::Reuse {
                id: reference.id,
                keep_incoming_pdfs,
            },
        );
        apply(&workspace, request.clone());
        apply(&workspace, request);
        assert_eq!(workspace.info().unwrap().reference_count, 1);
        assert_eq!(attachments().len(), if keep_incoming_pdfs { 2 } else { 1 });
    }

    for (index, choice) in [ReferenceChoice::Separate, ReferenceChoice::Skip]
        .into_iter()
        .enumerate()
    {
        let source = temp.path().join(format!("conflict-{index}.zip"));
        let mut conflict_metadata = metadata.clone();
        conflict_metadata["title"] = json!("同文件的另一份书目");
        paper_zip(
            &source,
            &format!("冲突选题 {index}"),
            conflict_metadata,
            "paper.pdf",
            pdf,
            None,
        );
        let mut request = request(&source, direction);
        assert_eq!(
            workspace.preview_import(request.clone()).unwrap_err().code,
            "REFERENCE_REVIEW_REQUIRED"
        );
        request.reference_choices.insert("paper".into(), choice);
        apply(&workspace, request);
    }
    assert_eq!(workspace.info().unwrap().topic_count, 6);
    assert_eq!(workspace.info().unwrap().reference_count, 2);
    let paths: std::collections::BTreeSet<_> = attachments()
        .into_iter()
        .map(|record| workspace.attachment_info(record.id).unwrap().relative_path)
        .collect();
    assert_eq!(paths.len(), 2);
    assert!(workspace.doctor().unwrap().healthy);
}

#[test]
fn archived_paper_and_matching_attachment_require_separate_restore_before_reuse() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "归档文献").unwrap();
    let direction = add_direction(&workspace);
    let metadata = json!({"title":"可复用论文","type":"article","authors":["作者"],"year":2024});
    let pdf = b"%PDF-1.4\n% same paper\n%%EOF\n";
    let original = temp.path().join("original.zip");
    paper_zip(
        &original,
        "第一个选题",
        metadata.clone(),
        "paper.pdf",
        pdf,
        None,
    );
    apply(&workspace, request(&original, direction));
    let paper = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let link = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(paper.id),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["relation_type"] == "attachment_link")
        .unwrap();
    let attachment: Uuid = serde_json::from_value(link.fields["to_id"].clone()).unwrap();
    let ids = [paper.id, attachment, link.id];
    let operations:Vec<_>=ids.iter().map(|id|json!({
        "action":"archive","id":id,"expect_revision":workspace.record(*id).unwrap().revision,"archived":true
    })).collect();
    workspace
        .apply_batch(Uuid::new_v4(), json!({"operations":operations}))
        .unwrap();

    let renamed = temp.path().join("renamed.zip");
    paper_zip(
        &renamed,
        "第二个选题",
        metadata,
        "不同文件名.pdf",
        pdf,
        None,
    );
    let mut options = request(&renamed, direction);
    let conflict = workspace.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    let candidate = &conflict.details["conflicts"][0]["candidates"][0];
    assert_eq!(candidate["id"], json!(paper.id));
    let archived = candidate["archived_records"].as_array().unwrap();
    for id in ids {
        assert!(archived.iter().any(|record| record["id"] == json!(id)));
    }
    options.reference_choices.insert(
        "paper".into(),
        ReferenceChoice::Reuse {
            id: paper.id,
            keep_incoming_pdfs: true,
        },
    );
    assert_eq!(
        workspace.preview_import(options.clone()).unwrap_err().code,
        "REFERENCE_REVIEW_REQUIRED"
    );
    assert!(
        ids.iter()
            .all(|id| workspace.record(*id).unwrap().archived_at.is_some())
    );

    let mut separate = options.clone();
    separate
        .reference_choices
        .insert("paper".into(), ReferenceChoice::Separate);
    let separate_plan = workspace.preview_import(separate).unwrap();
    let separate_attachment = separate_plan["report"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["record_key"] == "pdf")
        .unwrap();
    assert_eq!(separate_attachment["action"], "create");
    assert_ne!(separate_attachment["target"]["id"], json!(attachment));
    assert!(
        ids.iter()
            .all(|id| workspace.record(*id).unwrap().archived_at.is_some())
    );

    let operations:Vec<_>=ids.iter().map(|id|json!({
        "action":"archive","id":id,"expect_revision":workspace.record(*id).unwrap().revision,"archived":false
    })).collect();
    workspace
        .apply_batch(Uuid::new_v4(), json!({"operations":operations}))
        .unwrap();
    apply(&workspace, options.clone());
    assert!(
        ids.iter()
            .all(|id| workspace.record(*id).unwrap().archived_at.is_none())
    );
    assert_eq!(workspace.info().unwrap().reference_count, 1);
    assert_eq!(
        workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Attachment),
                ..Default::default()
            })
            .unwrap()
            .items
            .len(),
        1
    );

    let current = workspace.record(paper.id).unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"archive","id":paper.id,"expect_revision":current.revision,"archived":true
            }]}),
        )
        .unwrap();
    options.reference_choices.clear();
    workspace.preview_import(options).unwrap();
    assert!(workspace.record(paper.id).unwrap().archived_at.is_some());
}

#[test]
fn general_direction_import_reviews_archived_papers_and_keeps_direction_metadata_optional() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "方向文献").unwrap();
    let paper = Uuid::new_v4();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"create","kind":"reference","id":paper,"fields":{
                    "title":"方向文献","type":"article","doi":"10.1234/direction"}},
                {"action":"archive","id":paper,"expect_revision":1,"archived":true}
            ]}),
        )
        .unwrap();
    let package = json!({
        "manifest":{"format":"research-topic-package","schema_version":"1.0",
            "package_id":Uuid::new_v4(),"package_type":"direction","title":"方向及文献",
            "created_at":"2026-11-29T00:00:00Z","source":{"kind":"manual"},
            "roots":[{"local":"direction"}],"records_file":"records.json"},
        "records":[
            {"record_key":"direction","kind":"category","op":"create","fields":{"title":"新方向","role":"direction"}},
            {"record_key":"paper","kind":"reference","op":"create","fields":{"title":"方向文献","type":"article","doi":"10.1234/direction"}},
            {"record_key":"link","kind":"relation","op":"create","fields":{"relation_type":"reference_link",
                "from":{"local":"direction"},"from_type":"category","to":{"local":"paper"},"to_type":"reference"}}
        ]
    });
    let path = temp.path().join("direction.json");
    fs::write(&path, serde_json::to_vec(&package).unwrap()).unwrap();
    let mut options = ImportRequest {
        path,
        ..Default::default()
    };
    let conflict = workspace.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    assert!(
        conflict.details["conflicts"][0]["candidates"][0]["archived_records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|record| record["id"] == json!(paper))
    );
    options.reference_choices.insert(
        "paper".into(),
        ReferenceChoice::Reuse {
            id: paper,
            keep_incoming_pdfs: true,
        },
    );
    assert_eq!(
        workspace.preview_import(options.clone()).unwrap_err().code,
        "REFERENCE_REVIEW_REQUIRED"
    );
    let archived = workspace.record(paper).unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"archive","id":paper,"expect_revision":archived.revision,"archived":false
            }]}),
        )
        .unwrap();
    apply(&workspace, options);
    assert_eq!(workspace.info().unwrap().reference_count, 1);
    assert!(workspace.record(paper).unwrap().archived_at.is_none());

    let other = Workspace::create(temp.path().join("other"), "方向附件").unwrap();
    let mut no_metadata = package;
    no_metadata["manifest"]["package_id"] = json!(Uuid::new_v4());
    no_metadata["records"][1]["fields"] = json!({"title":"资料不完整","type":"article"});
    no_metadata["records"].as_array_mut().unwrap().extend([
        json!({"record_key":"pdf","kind":"attachment","op":"create","fields":{
            "display_name":"paper.pdf","asset_file":"assets/paper.pdf"}}),
        json!({"record_key":"pdf_link","kind":"relation","op":"create","fields":{
            "relation_type":"attachment_link","from":{"local":"paper"},"from_type":"reference",
            "to":{"local":"pdf"},"to_type":"attachment"}}),
    ]);
    let zip_path = temp.path().join("direction.zip");
    let mut zip = ZipWriter::new(fs::File::create(&zip_path).unwrap());
    zip.start_file("package.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(&no_metadata).unwrap())
        .unwrap();
    zip.start_file("assets/paper.pdf", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"%PDF-1.4\n% direction paper\n%%EOF\n")
        .unwrap();
    zip.finish().unwrap();
    apply(
        &other,
        ImportRequest {
            path: zip_path,
            ..Default::default()
        },
    );
    assert_eq!(other.info().unwrap().reference_count, 1);
}

#[test]
fn package_alias_checks_archived_attachment_of_reused_local_paper() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "包内复用归档附件").unwrap();
    let direction = add_direction(&workspace);
    let fields = json!({"title":"同一论文","type":"article","doi":"10.1234/alias"});
    let old_pdf = b"%PDF-1.4\n% old\n%%EOF\n";
    let new_pdf = b"%PDF-1.4\n% new\n%%EOF\n";
    let original = temp.path().join("original.zip");
    paper_zip(
        &original,
        "已有选题",
        fields.clone(),
        "old.pdf",
        old_pdf,
        None,
    );
    apply(&workspace, request(&original, direction));
    let paper = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let link = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(paper.id),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["relation_type"] == "attachment_link")
        .unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"archive","id":link.id,"expect_revision":link.revision,"archived":true
            }]}),
        )
        .unwrap();
    let package = temp.path().join("two.zip");
    duplicate_paper_package(&package, fields.clone(), fields, new_pdf, old_pdf, "pdf");
    let mut options = request(&package, direction);
    assert_eq!(
        workspace.preview_import(options.clone()).unwrap_err().code,
        "REFERENCE_REVIEW_REQUIRED"
    );
    options.reference_choices.insert(
        "paper_b".into(),
        ReferenceChoice::ReusePackage {
            record_key: "paper_a".into(),
            keep_incoming_pdfs: true,
        },
    );
    assert_eq!(
        workspace.preview_import(options.clone()).unwrap_err().code,
        "REFERENCE_REVIEW_REQUIRED"
    );
    options.reference_choices.insert(
        "paper_a".into(),
        ReferenceChoice::Reuse {
            id: paper.id,
            keep_incoming_pdfs: true,
        },
    );
    let conflict = workspace.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    assert_eq!(conflict.details["conflicts"][0]["record_key"], "paper_b");
    assert!(
        conflict.details["conflicts"][0]["candidates"][0]["archived_records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|record| record["id"] == json!(link.id))
    );
    let archived = workspace.record(link.id).unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"archive","id":link.id,"expect_revision":archived.revision,"archived":false
            }]}),
        )
        .unwrap();
    apply(&workspace, options);
    assert_eq!(workspace.info().unwrap().reference_count, 1);
    assert!(workspace.record(link.id).unwrap().archived_at.is_none());
}

#[test]
fn continuing_other_topics_does_not_force_restore_of_an_unrelated_archived_paper() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "分批导入").unwrap();
    let direction = add_direction(&workspace);
    let package = json!({
        "manifest":{"format":"research-topic-package","schema_version":"1.0",
            "package_id":Uuid::new_v4(),"package_type":"selection","title":"分批选题",
            "created_at":"2026-11-29T00:00:00Z","source":{"kind":"manual"},
            "roots":[{"local":"first"},{"local":"second"}],"records_file":"records.json"},
        "records":[
            {"record_key":"first","kind":"topic","op":"create","fields":{"title":"已有选题"}},
            {"record_key":"second","kind":"topic","op":"create","fields":{"title":"无关选题"}},
            {"record_key":"paper","kind":"reference","op":"create","fields":{"title":"旧文献","type":"article","doi":"10.1234/old"}},
            {"record_key":"cite","kind":"relation","op":"create","fields":{"relation_type":"reference_link",
                "from":{"local":"first"},"from_type":"topic","to":{"local":"paper"},"to_type":"reference"}}
        ]
    });
    let path = temp.path().join("selection.json");
    fs::write(&path, serde_json::to_vec(&package).unwrap()).unwrap();
    let partial = ImportRequest {
        selected_roots: Some(vec!["first".into()]),
        ..request(&path, direction)
    };
    apply(&workspace, partial);
    let paper = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"archive","id":paper.id,"expect_revision":paper.revision,"archived":true
            }]}),
        )
        .unwrap();
    apply(&workspace, request(&path, direction));
    assert_eq!(workspace.info().unwrap().topic_count, 2);
    assert!(workspace.record(paper.id).unwrap().archived_at.is_some());
}

#[test]
fn general_create_import_checks_topic_papers_and_keeps_other_references_in_scope() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "通用导入文献").unwrap();
    let direction = add_direction(&workspace);
    let metadata =
        json!({"title":"无 DOI 的论文","type":"article","authors":["示例作者"],"year":2024});
    let pdf = b"%PDF-1.4\n% same paper\n%%EOF\n";
    let original = temp.path().join("original.zip");
    paper_zip(
        &original,
        "已有选题",
        metadata.clone(),
        "original.pdf",
        pdf,
        None,
    );
    apply(&workspace, request(&original, direction));
    let existing = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let original_link = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|row| row.fields["relation_type"] == "reference_link")
        .unwrap();
    let original_evidence = Uuid::new_v4();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"create","kind":"reference_evidence","id":original_evidence,
                    "fields":{"relation_id":original_link.id,"purpose":"已有选题的证据"}}
            ]}),
        )
        .unwrap();

    let mut document = example();
    document["manifest"]["package_id"] = json!(Uuid::new_v4());
    document["manifest"]["package_type"] = json!("field");
    document["manifest"]["roots"] = json!([{"local":"field"}]);
    document["records"][0]["fields"]["title"] = json!("新目录中的选题");
    document["records"][0]["fields"]["direction"] = json!({"local":"new_direction"});
    document["records"][2]["fields"] = metadata.clone();
    document["records"][3]["id"] = json!(original_link.id);
    document["records"].as_array_mut().unwrap().extend([
        json!({"record_key":"field","kind":"category","op":"create",
            "fields":{"title":"新目录","role":"branch"}}),
        json!({"record_key":"new_direction","kind":"category","op":"create",
            "fields":{"title":"新方向","role":"direction","parent":{"local":"field"}}}),
        json!({"record_key":"pdf","kind":"attachment","op":"create",
            "fields":{"display_name":"renamed.pdf","asset_file":"assets/renamed.pdf"}}),
        json!({"record_key":"paper_pdf","kind":"relation","op":"create",
            "fields":{"relation_type":"attachment_link","from":{"local":"paper"},"from_type":"reference",
                "to":{"local":"pdf"},"to_type":"attachment"}}),
        json!({"record_key":"direction_paper","kind":"reference","op":"create",
            "fields":{"title":"方向历史资料","type":"article"}}),
        json!({"record_key":"direction_pdf","kind":"attachment","op":"create",
            "fields":{"display_name":"direction.pdf","asset_file":"assets/direction.pdf"}}),
        json!({"record_key":"direction_paper_link","kind":"relation","op":"create",
            "fields":{"relation_type":"reference_link","from":{"local":"new_direction"},"from_type":"category",
                "to":{"local":"direction_paper"},"to_type":"reference"}}),
        json!({"record_key":"direction_pdf_link","kind":"relation","op":"create",
            "fields":{"relation_type":"attachment_link","from":{"local":"direction_paper"},"from_type":"reference",
                "to":{"local":"direction_pdf"},"to_type":"attachment"}}),
        json!({"record_key":"shared_direction_link","kind":"relation","op":"create",
            "fields":{"relation_type":"reference_link","from":{"local":"new_direction"},"from_type":"category",
                "to":{"local":"paper"},"to_type":"reference"}}),
        json!({"record_key":"paper_evidence","id":original_evidence,"kind":"reference_evidence","op":"create",
            "fields":{"relation":{"local":"paper_link"},"purpose":"新选题的证据"}}),
    ]);
    let package = temp.path().join("field.zip");
    let mut zip = ZipWriter::new(fs::File::create(&package).unwrap());
    zip.start_file("package.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(&document).unwrap())
        .unwrap();
    zip.start_file("assets/renamed.pdf", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(pdf).unwrap();
    zip.start_file("assets/direction.pdf", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"%PDF-1.4\n% direction material\n%%EOF\n")
        .unwrap();
    zip.finish().unwrap();
    let result = apply(
        &workspace,
        ImportRequest {
            path: package,
            ..Default::default()
        },
    );
    assert!(
        result["data"]["report"]["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["record_key"] == "paper"
                && row["action"] == "reuse"
                && row["target"]["id"] == json!(existing.id))
    );
    let imported_records = result["data"]["report"]["records"].as_array().unwrap();
    let new_link = imported_records
        .iter()
        .find(|row| row["record_key"] == "paper_link")
        .unwrap();
    let new_evidence = imported_records
        .iter()
        .find(|row| row["record_key"] == "paper_evidence")
        .unwrap();
    assert_ne!(new_link["target"]["id"], json!(original_link.id));
    assert_ne!(new_evidence["target"]["id"], json!(original_evidence));
    let evidence_id = Uuid::parse_str(new_evidence["target"]["id"].as_str().unwrap()).unwrap();
    assert_eq!(
        workspace.record(evidence_id).unwrap().fields["relation_id"],
        new_link["target"]["id"]
    );
    assert_eq!(workspace.info().unwrap().reference_count, 2);

    document["manifest"]["package_id"] = json!(Uuid::new_v4());
    document["records"][0]["fields"]["title"] = json!("跳过共享文献的选题");
    document["records"].as_array_mut().unwrap().retain(|row| {
        !matches!(
            row["record_key"].as_str(),
            Some(
                "direction_paper" | "direction_pdf" | "direction_paper_link" | "direction_pdf_link"
            )
        )
    });
    let skipped = temp.path().join("field-skip.zip");
    let mut zip = ZipWriter::new(fs::File::create(&skipped).unwrap());
    zip.start_file("package.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(&document).unwrap())
        .unwrap();
    zip.start_file("assets/renamed.pdf", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"%PDF-1.4\n% another version\n%%EOF\n")
        .unwrap();
    zip.finish().unwrap();
    let mut skip_request = ImportRequest {
        path: skipped,
        ..Default::default()
    };
    assert_eq!(
        workspace
            .preview_import(skip_request.clone())
            .unwrap_err()
            .code,
        "REFERENCE_REVIEW_REQUIRED"
    );
    skip_request
        .reference_choices
        .insert("paper".into(), ReferenceChoice::Skip);
    apply(&workspace, skip_request);
    assert_eq!(workspace.info().unwrap().reference_count, 2);

    let conflict = temp.path().join("conflict.zip");
    paper_zip(
        &conflict,
        "通用入口的选题",
        metadata,
        "new-version.pdf",
        b"%PDF-1.4\n% another version\n%%EOF\n",
        None,
    );
    let mut general = request(&conflict, direction);
    general.topics_only = false;
    assert_eq!(
        workspace.preview_import(general.clone()).unwrap_err().code,
        "REFERENCE_REVIEW_REQUIRED"
    );
    general.reference_choices.insert(
        "paper".into(),
        ReferenceChoice::Reuse {
            id: existing.id,
            keep_incoming_pdfs: false,
        },
    );
    apply(&workspace, general);
    assert_eq!(workspace.info().unwrap().reference_count, 2);

    let invalid = temp.path().join("missing-metadata.zip");
    paper_zip(
        &invalid,
        "信息不全",
        json!({"title":"未知出处","type":"article"}),
        "missing.pdf",
        b"%PDF-1.4\n% different paper\n%%EOF\n",
        None,
    );
    let mut general = request(&invalid, direction);
    general.topics_only = false;
    assert_eq!(
        workspace.preview_import(general).unwrap_err().code,
        "REFERENCE_METADATA_REQUIRED"
    );
    assert!(workspace.doctor().unwrap().healthy);
}

#[test]
fn paper_pdfs_require_identifying_metadata_and_verify_declared_sha256() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "书目与散列校验").unwrap();
    let direction = add_direction(&workspace);
    let source = temp.path().join("paper.zip");
    let pdf = b"%PDF-1.4\n% synthetic sample\n%%EOF\n";
    paper_zip(
        &source,
        "资料不全",
        json!({"title":"无出处的论文","type":"article"}),
        "paper.pdf",
        pdf,
        None,
    );
    let mut skip = request(&source, direction);
    let missing = workspace.preview_import(skip.clone()).unwrap_err();
    assert_eq!(missing.code, "REFERENCE_METADATA_REQUIRED");
    assert_eq!(missing.details["record_key"], "paper");
    let revision = missing.details["workspace_revision"].as_i64().unwrap();
    skip.expected_package_fingerprint = Some(
        missing.details["package_fingerprint"]
            .as_str()
            .unwrap()
            .to_owned(),
    );
    skip.reviewed_reference_revision = Some(revision);
    skip.reference_choices
        .insert("paper".into(), ReferenceChoice::Skip);
    assert_eq!(workspace.info().unwrap().topic_count, 0);
    apply(&workspace, skip);
    let after_skip = workspace.info().unwrap();
    assert_eq!(after_skip.topic_count, 1);
    assert_eq!(after_skip.reference_count, 0);
    assert!(
        workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Attachment),
                ..Default::default()
            })
            .unwrap()
            .items
            .is_empty()
    );
    paper_zip(
        &source,
        "散列错误",
        json!({"title":"题名","type":"article","url":"https://example.org/paper"}),
        "paper.pdf",
        pdf,
        Some(&"0".repeat(64)),
    );
    assert_eq!(
        workspace
            .preview_import(request(&source, direction))
            .unwrap_err()
            .code,
        "ASSET_HASH_MISMATCH"
    );
    assert_eq!(workspace.info().unwrap(), after_skip);
}

#[test]
fn paper_urls_normalize_authority_but_keep_case_sensitive_components() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "网址文献").unwrap();
    let direction = add_direction(&workspace);
    let first = temp.path().join("first.zip");
    paper_zip(
        &first,
        "第一选题",
        json!({"title":"第一来源","type":"article",
        "url":"HTTPS://Example.COM:443/Paper?ID=A"}),
        "paper.pdf",
        b"%PDF-1.4\n% first\n%%EOF\n",
        None,
    );
    apply(&workspace, request(&first, direction));
    let reference = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let same = temp.path().join("same.zip");
    paper_zip(
        &same,
        "第二选题",
        json!({"title":"另一题名","type":"article",
        "url":"https://example.com/Paper?ID=A"}),
        "other.pdf",
        b"%PDF-1.4\n% second\n%%EOF\n",
        None,
    );
    let conflict = workspace
        .preview_import(request(&same, direction))
        .unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    assert_eq!(
        conflict.details["conflicts"][0]["candidates"][0]["id"],
        json!(reference.id)
    );

    let different = temp.path().join("different.zip");
    paper_zip(
        &different,
        "第三选题",
        json!({"title":"不同路径","type":"article",
        "url":"https://example.com/paper?ID=A"}),
        "different.pdf",
        b"%PDF-1.4\n% third\n%%EOF\n",
        None,
    );
    apply(&workspace, request(&different, direction));
    assert_eq!(workspace.info().unwrap().reference_count, 2);

    let invalid = temp.path().join("invalid.zip");
    paper_zip(
        &invalid,
        "无效网址",
        json!({"title":"不完整地址","type":"article",
        "url":"https://:443/path"}),
        "invalid.pdf",
        b"%PDF-1.4\n% fourth\n%%EOF\n",
        None,
    );
    let error = workspace
        .preview_import(request(&invalid, direction))
        .unwrap_err();
    assert!(matches!(
        error.code,
        "REFERENCE_METADATA_REQUIRED" | "INVALID_FIELD"
    ));
}

#[test]
fn topic_import_reuses_doi_across_doi_and_identifier_fields() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "DOI 复用").unwrap();
    let direction = add_direction(&workspace);
    let pdf = b"%PDF-1.4\n% same paper\n%%EOF\n";
    let first = temp.path().join("first.zip");
    paper_zip(
        &first,
        "第一个选题",
        json!({"title":"同一文献","type":"article",
        "identifiers":{"DOI":"doi: https://doi.org/10.1234/Example"}}),
        "first.pdf",
        pdf,
        None,
    );
    apply(&workspace, request(&first, direction));
    let paper = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let second = temp.path().join("second.zip");
    paper_zip(
        &second,
        "第二个选题",
        json!({"title":"同一文献","type":"article",
        "doi":"doi.org/10.1234/example"}),
        "renamed.pdf",
        pdf,
        None,
    );
    let result = apply(&workspace, request(&second, direction));
    assert!(
        result["data"]["report"]["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|record| record["record_key"] == "paper"
                && record["action"] == "reuse"
                && record["target"]["id"] == json!(paper.id))
    );
    assert_eq!(workspace.info().unwrap().reference_count, 1);
    assert_eq!(
        workspace
            .list_records(RecordQuery {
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
fn topic_import_matches_doi_resolver_urls_and_reviews_different_pdf_versions() {
    let temp = tempfile::tempdir().unwrap();
    let doi = json!({"title":"同一论文","type":"article","doi":"10.1234/Example/Part"});
    let url = json!({"title":"同一论文","type":"article",
        "url":"https://doi.org/10.1234/example%2Fpart#abstract"});
    for (index, (local, incoming)) in [(doi.clone(), url.clone()), (url, doi)]
        .into_iter()
        .enumerate()
    {
        let workspace =
            Workspace::create(temp.path().join(format!("workspace-{index}")), "DOI 链接").unwrap();
        let direction = add_direction(&workspace);
        let first = temp.path().join(format!("first-{index}.zip"));
        paper_zip(
            &first,
            "第一个选题",
            local,
            "first.pdf",
            b"%PDF-1.4\nversion one\n%%EOF\n",
            None,
        );
        apply(&workspace, request(&first, direction));
        let reference = workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Reference),
                ..Default::default()
            })
            .unwrap()
            .items
            .remove(0);
        let second = temp.path().join(format!("second-{index}.zip"));
        paper_zip(
            &second,
            "第二个选题",
            incoming,
            "second.pdf",
            b"%PDF-1.4\nversion two\n%%EOF\n",
            None,
        );
        let mut options = request(&second, direction);
        let conflict = workspace.preview_import(options.clone()).unwrap_err();
        assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
        assert_eq!(
            conflict.details["conflicts"][0]["candidates"][0]["id"],
            json!(reference.id)
        );
        assert_eq!(
            conflict.details["conflicts"][0]["candidates"][0]["pdf_differs"],
            true
        );
        options.reference_choices.insert(
            "paper".into(),
            ReferenceChoice::Reuse {
                id: reference.id,
                keep_incoming_pdfs: true,
            },
        );
        apply(&workspace, options);
        assert_eq!(workspace.info().unwrap().reference_count, 1);
        assert_eq!(
            workspace
                .list_records(RecordQuery {
                    kind: Some(Kind::Attachment),
                    ..Default::default()
                })
                .unwrap()
                .items
                .len(),
            2
        );
    }
}

#[test]
fn topic_import_reviews_conflicting_reference_type_url_and_abstract() {
    let temp = tempfile::tempdir().unwrap();
    let pdf = b"%PDF-1.4\n% same paper\n%%EOF\n";
    let long_abstract = format!("{} 原始结论", "证".repeat(1200));
    let original = json!({"title":"同一论文", "type":"article", "doi":"10.1234/same",
        "url":"https://example.invalid/Paper", "abstract":long_abstract});
    for field in ["type", "url", "abstract", "abstract_case", "identifiers"] {
        let workspace = Workspace::create(temp.path().join(field), field).unwrap();
        let direction = add_direction(&workspace);
        let first = temp.path().join(format!("{field}-first.zip"));
        let mut local = original.clone();
        if field == "identifiers" {
            local["identifiers"] = json!({"doi":"10.1234/other"});
        } else if field == "abstract_case" {
            local["abstract"] = json!("The P value is measured.");
        }
        paper_zip(&first, "第一个选题", local, "paper.pdf", pdf, None);
        apply(&workspace, request(&first, direction));
        let reference = workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Reference),
                ..Default::default()
            })
            .unwrap()
            .items
            .remove(0);
        let mut incoming = original.clone();
        if field == "abstract_case" {
            incoming["abstract"] = json!("The p value is measured.");
        } else if field != "identifiers" {
            incoming[field] = match field {
                "type" => json!("preprint"),
                "url" => json!("https://example.invalid/paper"),
                _ => json!(format!("{} 不同结论", "证".repeat(1200))),
            };
        }
        let second = temp.path().join(format!("{field}-second.zip"));
        paper_zip(&second, "第二个选题", incoming, "renamed.pdf", pdf, None);
        let mut options = request(&second, direction);
        let before = workspace.info().unwrap();
        let error = workspace.preview_import(options.clone()).unwrap_err();
        assert_eq!(error.code, "REFERENCE_REVIEW_REQUIRED");
        let conflict = &error.details["conflicts"][0];
        let candidate = &conflict["candidates"][0];
        assert_eq!(candidate["id"], json!(reference.id));
        let expected_difference = if field == "abstract_case" {
            "abstract"
        } else {
            field
        };
        assert!(
            candidate["differences"]
                .as_array()
                .unwrap()
                .contains(&json!(expected_difference))
        );
        assert_eq!(conflict["source"]["type"].is_string(), true);
        if field == "abstract" {
            assert_eq!(conflict["source"]["abstract_truncated"], true);
            assert_eq!(candidate["reference"]["abstract_truncated"], true);
        }
        assert_eq!(workspace.info().unwrap(), before);
        options.reference_choices.insert(
            "paper".into(),
            ReferenceChoice::Reuse {
                id: reference.id,
                keep_incoming_pdfs: true,
            },
        );
        apply(&workspace, options);
        assert_eq!(workspace.info().unwrap().reference_count, 1);
        assert_eq!(
            workspace.record(reference.id).unwrap().fields,
            reference.fields
        );
    }
}

#[test]
fn topic_import_ignores_equivalent_url_and_abstract_formatting() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("工作区"), "规范化书目").unwrap();
    let direction = add_direction(&workspace);
    let pdf = b"%PDF-1.4\n% same paper\n%%EOF\n";
    let first = temp.path().join("first.zip");
    let metadata = json!({"title":"同一论文", "type":"article", "doi":"10.1234/same",
        "url":"HTTPS://Example.COM:443/Paper", "abstract":"第一行\n  第二行"});
    paper_zip(
        &first,
        "第一个选题",
        metadata.clone(),
        "paper.pdf",
        pdf,
        None,
    );
    apply(&workspace, request(&first, direction));
    let mut equivalent = metadata;
    equivalent["url"] = json!("https://example.com/Paper");
    equivalent["abstract"] = json!("第一行 第二行");
    equivalent["type"] = json!("other");
    let second = temp.path().join("second.zip");
    paper_zip(&second, "第二个选题", equivalent, "renamed.pdf", pdf, None);
    apply(&workspace, request(&second, direction));
    assert_eq!(workspace.info().unwrap().reference_count, 1);
}

#[test]
fn direction_import_rejects_directory_records_and_json_cannot_read_neighboring_files() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "范围验收").unwrap();
    let direction = add_direction(&workspace);
    let original = workspace.info().unwrap();

    let mut document = example();
    document["records"].as_array_mut().unwrap().push(json!({
        "record_key":"folder","kind":"category","op":"create","fields":{"title":"目录","role":"branch"}
    }));
    let plain = temp.path().join("混有目录.json");
    fs::write(&plain, serde_json::to_vec(&document).unwrap()).unwrap();
    assert_eq!(
        workspace
            .preview_import(request(&plain, direction))
            .unwrap_err()
            .code,
        "INVALID_TOPIC_PACKAGE"
    );
    assert_eq!(workspace.info().unwrap(), original);

    let mut document = example();
    document["records"][1]
        .as_object_mut()
        .unwrap()
        .remove("body");
    document["records"][1]["fields"]["body_file"] = json!("neighbor.md");
    fs::write(temp.path().join("neighbor.md"), "工作区之外的文件").unwrap();
    fs::write(&plain, serde_json::to_vec(&document).unwrap()).unwrap();
    assert_eq!(
        workspace
            .preview_import(request(&plain, direction))
            .unwrap_err()
            .code,
        "INVALID_PACKAGE"
    );
    assert_eq!(workspace.info().unwrap(), original);
}

#[test]
fn selected_topics_stay_under_the_requested_direction() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "选题选区").unwrap();
    let direction = add_direction(&workspace);
    let other = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":other,"fields":{"title":"其他方向","role":"direction"}}
    ]})).unwrap();
    let mut document = example();
    document["manifest"]["package_type"] = json!("selection");
    document["manifest"]["roots"] = json!([{"local":"topic"},{"local":"second"}]);
    document["records"].as_array_mut().unwrap().push(json!({
        "record_key":"second","op":"create","kind":"topic","id":Uuid::new_v4(),
        "fields":{"title":"第二个候选选题","direction":{"id":other}}
    }));
    let source = temp.path().join("多选题.json");
    fs::write(&source, serde_json::to_vec(&document).unwrap()).unwrap();
    let selected = ImportRequest {
        selected_roots: Some(vec!["second".into()]),
        ..request(&source, direction)
    };
    apply(&workspace, selected.clone());
    let topic = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Topic),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    assert_eq!(topic.title(), "第二个候选选题");
    assert_eq!(workspace.info().unwrap().topic_count, 1);
    let wrong_direction = ImportRequest {
        target_parent_id: Some(other),
        ..selected
    };
    assert_eq!(
        workspace.preview_import(wrong_direction).unwrap_err().code,
        "IMPORT_MAPPING_CONFLICT"
    );

    apply(&workspace, request(&source, direction));
    assert_eq!(workspace.info().unwrap().topic_count, 2);
    assert_eq!(workspace.info().unwrap().category_count, 2);
    assert!(workspace.doctor().unwrap().healthy);
}

#[test]
fn selecting_one_topic_keeps_nested_evidence_in_its_paper_notes() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "选题文献选区").unwrap();
    let direction = add_direction(&workspace);
    let mut document = example();
    document["manifest"]["package_type"] = json!("selection");
    document["manifest"]["roots"] = json!([{"local":"topic"},{"local":"other_topic"}]);
    document["records"].as_array_mut().unwrap().extend([
        json!({"record_key":"other_topic","op":"create","kind":"topic",
            "fields":{"title":"共享文献的未选选题"}}),
        json!({"record_key":"other_topic_link","op":"create","kind":"relation",
            "fields":{"relation_type":"reference_link","from":{"local":"other_topic"},"from_type":"topic",
                "to":{"local":"paper"},"to_type":"reference"}}),
        json!({"record_key":"paper_note","op":"create","kind":"section","body":"阅读笔记中的原始方法。",
            "fields":{"owner":{"local":"paper"},"owner_type":"reference","key":"notes","title":"阅读笔记"}}),
        json!({"record_key":"note_reference","op":"create","kind":"relation",
            "fields":{"relation_type":"reference_link","from":{"local":"paper_note"},"from_type":"section",
                "to":{"local":"paper"},"to_type":"reference"}}),
        json!({"record_key":"note_evidence","op":"create","kind":"reference_evidence",
            "fields":{"relation":{"local":"note_reference"},"purpose":"核对原始方法","locator":{"page":"9"}}}),
    ]);
    let path = temp.path().join("选题和阅读笔记.json");
    fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
    let selected = ImportRequest {
        selected_roots: Some(vec!["topic".into()]),
        ..request(&path, direction)
    };

    let preview = workspace.preview_import(selected.clone()).unwrap();
    let plan = preview["plan"].as_str().unwrap();
    let result = workspace
        .apply_import(Uuid::new_v4(), selected, plan.into())
        .unwrap();
    let mapping = |report: &Value, key: &str| {
        let row = report["records"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["record_key"] == key)
            .unwrap();
        assert_eq!(row["action"], "create");
        Uuid::parse_str(row["target"]["id"].as_str().unwrap()).unwrap()
    };
    let applied = &result["data"]["report"];
    for key in ["paper_note", "note_reference", "note_evidence"] {
        assert_eq!(mapping(&preview["report"], key), mapping(applied, key));
    }
    let note_id = mapping(applied, "paper_note");
    let note = workspace.markdown(note_id).unwrap();
    assert_eq!(note.record.scope_id, Some(mapping(applied, "paper")));
    assert_eq!(note.body.as_deref(), Some("阅读笔记中的原始方法。"));
    let link_id = mapping(applied, "note_reference");
    assert_eq!(workspace.record(link_id).unwrap().scope_id, Some(note_id));
    let evidence = workspace.record(mapping(applied, "note_evidence")).unwrap();
    assert_eq!(evidence.scope_id, Some(link_id));
    assert_eq!(evidence.fields["locator"]["page"], "9");
    assert_eq!(workspace.info().unwrap().topic_count, 1);
    assert_eq!(workspace.info().unwrap().reference_count, 1);
    assert!(workspace.doctor().unwrap().healthy);
}

#[test]
fn repeated_import_reports_local_edits_and_does_not_recreate_purged_topics() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "重复导入").unwrap();
    let direction = add_direction(&workspace);
    let mut document = example();
    document["manifest"]["package_type"] = json!("selection");
    document["manifest"]["roots"] = json!([{"local":"topic"},{"local":"second"}]);
    document["records"].as_array_mut().unwrap().push(json!({
        "record_key":"second","kind":"topic","op":"create","fields":{"title":"保留的选题"}
    }));
    let source = temp.path().join("多选题.json");
    fs::write(&source, serde_json::to_vec(&document).unwrap()).unwrap();
    let options = request(&source, direction);
    let receipt = apply(&workspace, options.clone());
    let operation = Uuid::parse_str(receipt["operation_id"].as_str().unwrap()).unwrap();
    let rows = receipt["data"]["report"]["records"].as_array().unwrap();
    let topic = Uuid::parse_str(
        rows.iter()
            .find(|row| row["record_key"] == "topic")
            .unwrap()["target"]["id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let current = workspace.record(topic).unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{"action":"update","id":topic,
        "expect_revision":current.revision,"fields":{"title":"本地修改"}}]}),
        )
        .unwrap();
    let preview = workspace.preview_import(options.clone()).unwrap();
    assert!(
        preview["report"]["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["record_key"] == "topic" && row["action"] == "already_modified")
    );
    assert_eq!(workspace.record(topic).unwrap().title(), "本地修改");

    let mutation = json!({"action":"delete","id":topic,"expect_revision":workspace.record(topic).unwrap().revision,"confirmed":true});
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
    let conflict = workspace.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "IMPORT_MAPPING_CONFLICT");
    assert_eq!(conflict.details["reason"], "in_trash");
    let batch = workspace.record(topic).unwrap().delete_batch_id.unwrap();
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
    let conflict = workspace.preview_import(options.clone()).unwrap_err();
    assert_eq!(conflict.code, "IMPORT_MAPPING_CONFLICT");
    assert_eq!(conflict.details["reason"], "missing");
    let retained = ImportRequest {
        selected_roots: Some(vec!["second".into()]),
        ..options
    };
    workspace.preview_import(retained).unwrap();
    let history = workspace.import_history_details(operation, 0).unwrap();
    assert!(
        history["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["record_key"] == "second")
    );
    assert!(
        !history["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["record_key"] == "topic")
    );
    assert_eq!(
        workspace.operation_status(operation).unwrap_err().code,
        "OPERATION_PURGED"
    );
    assert_eq!(
        workspace.preview_undo(operation).unwrap_err().code,
        "NO_UNDO_RECORDS"
    );
}

#[test]
fn directory_packages_are_available_through_general_import() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "格式验收").unwrap();
    let direction = add_direction(&workspace);
    let directory = temp.path().join("目录数据包");
    fs::create_dir(&directory).unwrap();
    fs::write(
        directory.join("package.json"),
        serde_json::to_vec(&example()).unwrap(),
    )
    .unwrap();
    let scoped = request(&directory, direction);
    let error = workspace.preview_import(scoped.clone()).unwrap_err();
    assert_eq!(error.code, "INVALID_TOPIC_PACKAGE");
    assert_eq!(workspace.info().unwrap().topic_count, 0);
    apply(
        &workspace,
        ImportRequest {
            topics_only: false,
            ..scoped
        },
    );
    assert_eq!(workspace.info().unwrap().topic_count, 1);
}

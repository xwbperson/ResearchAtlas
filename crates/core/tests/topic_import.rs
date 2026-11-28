use research_core::{ImportRequest, Kind, RecordQuery, Workspace, dispatch};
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
    let result = apply(&workspace, request(&archive, direction));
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

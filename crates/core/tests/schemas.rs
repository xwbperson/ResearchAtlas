use research_core::{
    AttachmentAdd, Kind, RecordQuery, TaskOptions, Workspace, dispatch, public_schema,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, io::Read, path::Path};
use uuid::Uuid;

#[test]
fn single_json_schema_checks_nested_manifest_and_inline_markdown() {
    let manifest = public_schema(Some("manifest")).unwrap();
    let records = public_schema(Some("records")).unwrap();
    let registry = jsonschema::Registry::new()
        .add(
            "https://researchatlas.invalid/specifications/manifest.schema.json",
            manifest,
        )
        .unwrap()
        .add(
            "https://researchatlas.invalid/specifications/records.schema.json",
            records,
        )
        .unwrap()
        .prepare()
        .unwrap();
    let schema = public_schema(Some("package")).unwrap();
    let validator = jsonschema::options()
        .with_registry(&registry)
        .offline()
        .should_validate_formats(true)
        .build(&schema)
        .unwrap();
    let mut example: Value = serde_json::from_str(include_str!(
        "../../../docs/v0.1.4/examples/最小选题导入.json"
    ))
    .unwrap();
    validator.validate(&example).unwrap();
    example["records"][1]["fields"]["body_file"] = json!("also.md");
    assert!(!validator.is_valid(&example));
}

#[test]
fn official_schemas_accept_the_supplied_examples_and_generated_task() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/v0.1.4/examples");
    for kind in ["manifest", "records"] {
        let schema = public_schema(Some(kind)).unwrap();
        let validator = jsonschema::options()
            .should_validate_formats(true)
            .build(&schema)
            .unwrap();
        for name in ["方向快照往返示例", "最小方向包示例"] {
            let raw = std::fs::read(base.join(name).join(format!("{kind}.json"))).unwrap();
            let value: Value = serde_json::from_slice(&raw).unwrap();
            if let Err(error) = validator.validate(&value) {
                panic!("{name}/{kind} {error}");
            }
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("题库"), "科研").unwrap();
    let parent = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let topic = Uuid::new_v4();
    let reference = Uuid::new_v4();
    let resource = Uuid::new_v4();
    let evaluation = Uuid::new_v4();
    let mut content = ws
        .templates()
        .unwrap()
        .into_iter()
        .find(|template| template.kind == "content" && template.applicable_to == ["direction"])
        .unwrap();
    content.id = Uuid::new_v4();
    content.version = 3;
    content.builtin = false;
    ws.create_template_version(Uuid::new_v4(), content.clone())
        .unwrap();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":parent,"kind":"category","fields":{"role":"branch","title":"示例领域"}},
        {"action":"create","id":direction,"kind":"category","fields":{"role":"direction","title":"示例方向","parent_id":parent,
            "summary":"示例方向的调研边界","keywords":["示例关键词"],
            "content_template_id":content.id,"content_template_version":content.version}},
        {"action":"create","id":topic,"kind":"topic","fields":{"title":"现有选题","direction_id":direction}},
        {"action":"create","id":reference,"kind":"reference","fields":{"type":"article","title":"选定的文献",
            "doi":"10.0000/task-synthetic","identifiers":{"arxiv":"2601.00001"}}},
        {"action":"create","id":resource,"kind":"resource","fields":{"type":"dataset","title":"未选定的资料"}},
        {"action":"create","id":evaluation,"kind":"evaluation","fields":{"owner_id":direction,"owner_type":"category",
            "owner_role_at_evaluation":"direction","template_snapshot":{"template_id":Uuid::new_v4(),"version":1,"title":"旧评分",
            "dimensions":[{"key":"impact","title":"影响","min":0,"max":10,"weight":1,"direction":"higher_better","anchors":{}}]},
            "scores":[{"dimension_key":"impact","value":6}]}}
    ]})).unwrap();
    ws.select_evaluation(
        Uuid::new_v4(),
        direction,
        ws.record(direction).unwrap().revision,
        Some(evaluation),
    )
    .unwrap();
    let sections = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items;
    let public = sections
        .iter()
        .find(|section| section.fields["key"] == "frontier")
        .unwrap();
    let personal = sections
        .iter()
        .find(|section| section.fields["key"] == "personal_notes")
        .unwrap();
    let public_text = "可以交给外部调研的合成正文";
    let personal_text = "独立私人内容哨兵";
    for (section, body) in [(public, public_text), (personal, personal_text)] {
        ws.apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{"action":"update","id":section.id,
            "expect_revision":section.revision,"expect_body_hash":section.body_hash,"body":body}]}),
        )
        .unwrap();
    }
    let attachment = temp.path().join("验收附件.bin");
    fs::write(&attachment, "未授权的附件字节哨兵").unwrap();
    ws.add_attachments(
        Uuid::new_v4(),
        AttachmentAdd {
            paths: vec![attachment],
            owner_id: Some(direction),
            expect_revision: None,
            folder_id: None,
        },
    )
    .unwrap();
    let options: TaskOptions = serde_json::from_value(json!({"target_id":direction,"create_topics":true,
        "topic_limit":3,"topic_markdown":true,"include_references":true,"include_evaluations":true,
        "read_only_refs":[reference],"update_sections":[public.id],"context_sections":[public.id],"task_type":"完整方向调研"})).unwrap();
    let mut denied = options.clone();
    denied.context_sections.insert(personal.id);
    assert_eq!(
        ws.register_task(Uuid::new_v4(), denied).unwrap_err().code,
        "INVALID_TARGET"
    );
    let task = ws.register_task(Uuid::new_v4(), options).unwrap();
    let task_value = serde_json::to_value(&task.payload).unwrap();
    let schema = public_schema(Some("task")).unwrap();
    let validator = jsonschema::options()
        .should_validate_formats(true)
        .build(&schema)
        .unwrap();
    validator.validate(&task_value).unwrap();
    let output = temp.path().join("实际调研任务.zip");
    ws.export_task(task.payload.task_id, &output).unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
    let mut files = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let mut body = String::new();
        entry.read_to_string(&mut body).unwrap();
        assert!(files.insert(entry.name().to_owned(), body).is_none());
    }
    assert_eq!(
        serde_json::from_str::<Value>(&files["task.json"]).unwrap(),
        task_value
    );
    assert_eq!(files["prompt.md"], task.prompt);
    assert!(files.contains_key("specifications/CLI.md"));
    assert!(files["specifications/调研任务与外部接口.md"].contains("](CLI.md)"));
    assert!(!files["specifications/调研任务与外部接口.md"].contains("../../specifications/CLI.md"));
    let entries = task_value["context_files"].as_array().unwrap();
    assert_eq!(files.len(), entries.len() + 2);
    for row in entries {
        let body = &files[row["path"].as_str().unwrap()];
        assert_eq!(row["size_bytes"], json!(body.len()));
        assert_eq!(
            row["sha256"],
            format!("{:x}", Sha256::digest(body.as_bytes()))
        );
    }
    assert_eq!(
        files[&format!("context/contents/{}.md", public.id)],
        public_text
    );
    assert!(
        !files
            .values()
            .any(|body| body.contains(personal_text) || body.contains("未授权的附件字节哨兵"))
    );
    let tree: Value = serde_json::from_str(&files["context/category_tree.json"]).unwrap();
    assert_eq!(tree[0]["id"], json!(parent));
    assert_eq!(tree[1]["id"], json!(direction));
    let records: Value = serde_json::from_str(&files["context/existing_records.json"]).unwrap();
    assert_eq!(records["target_fields"]["summary"], "示例方向的调研边界");
    assert_eq!(records["target_fields"]["keywords"], json!(["示例关键词"]));
    assert_eq!(records["topics"][0]["id"], json!(topic));
    assert_eq!(records["sections"].as_array().unwrap().len(), 1);
    assert_eq!(records["sections"][0]["id"], json!(public.id));
    assert_eq!(records["sections"][0]["key"], public.fields["key"]);
    assert_eq!(records["sections"][0]["title"], public.title());
    assert_eq!(records["sections"][0]["allow_update"], true);
    assert_eq!(
        records["sections"][0]["body_file"],
        format!("context/contents/{}.md", public.id)
    );
    assert_eq!(records["current_evaluation_id"], json!(evaluation));
    assert_eq!(
        records["content_template"],
        json!({"id":content.id,"version":3})
    );
    let materials = records["read_only_materials"].as_array().unwrap();
    assert_eq!(materials.len(), 1);
    assert_eq!(materials[0]["id"], json!(reference));
    assert_eq!(materials[0]["fields"]["doi"], "10.0000/task-synthetic");
    assert_eq!(materials[0]["fields"]["identifiers"]["arxiv"], "2601.00001");
    let templates: Vec<Value> = serde_json::from_str(&files["templates/versions.json"]).unwrap();
    assert!(
        templates
            .iter()
            .any(|template| template["id"] == json!(content.id) && template["version"] == 3)
    );
    assert_eq!(task_value["scope"]["topic_limit"], 3);
    assert!(files.contains_key("specifications/examples/最小方向包示例/records.json"));
    assert!(
        ws.root()
            .join("specifications/records.schema.json")
            .is_file()
    );

    let branch_task = ws
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({"target_id":parent,"create_directions":true})).unwrap(),
        )
        .unwrap();
    let output = temp.path().join("领域探索.zip");
    ws.export_task(branch_task.payload.task_id, &output)
        .unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
    let records: Value =
        serde_json::from_reader(archive.by_name("context/existing_records.json").unwrap()).unwrap();
    assert_eq!(
        records["child_categories"],
        json!([{"id":direction,"title":"示例方向",
            "role":"direction","revision":ws.record(direction).unwrap().revision,"archived":false}])
    );
    assert_eq!(records["topics"], json!([]));

    let first = dispatch(&ws, "task history", json!({"limit":1})).unwrap();
    let second = dispatch(
        &ws,
        "task history",
        json!({"limit":1,"cursor":first["next_cursor"]}),
    )
    .unwrap();
    assert_eq!(second["next_cursor"], Value::Null);
    assert_ne!(first["items"][0]["task_id"], second["items"][0]["task_id"]);
    assert!(first["items"][0].get("prompt").is_none());
    assert_eq!(first["items"][0]["return_count"], 0);
    ws.close_task(branch_task.payload.task_id, false).unwrap();
    let closed = dispatch(
        &ws,
        "task history",
        json!({"query":"领域","status":"closed"}),
    )
    .unwrap();
    assert_eq!(closed["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        closed["items"][0]["task_id"],
        json!(branch_task.payload.task_id)
    );

    rusqlite::Connection::open(ws.root().join("data/workspace.sqlite"))
        .unwrap()
        .execute(
            "UPDATE research_tasks SET context='{}' WHERE task_id=?1",
            [task.payload.task_id.to_string()],
        )
        .unwrap();
    let detail = ws.research_task(task.payload.task_id).unwrap();
    assert_eq!(detail.prompt, task.prompt);
    assert!(
        ws.doctor()
            .unwrap()
            .issues
            .iter()
            .any(|issue| issue.code == "TASK_CONTEXT_MISSING")
    );
    assert_eq!(
        ws.export_task(task.payload.task_id, &temp.path().join("缺失上下文.zip"))
            .unwrap_err()
            .code,
        "TASK_CONTEXT_MISSING",
    );

    let topic_task = ws
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({"target_id":topic,"include_references":true})).unwrap(),
        )
        .unwrap();
    let guide = "specifications/AI具体选题调研导入模板.md";
    assert!(topic_task.prompt.contains(guide));
    assert!(!files.contains_key(guide));
    let output = temp.path().join("具体选题调研.zip");
    ws.export_task(topic_task.payload.task_id, &output).unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
    let mut body = String::new();
    archive
        .by_name(guide)
        .unwrap()
        .read_to_string(&mut body)
        .unwrap();
    assert_eq!(
        body,
        include_str!("../../../docs/AI具体选题调研导入模板.md")
    );
}

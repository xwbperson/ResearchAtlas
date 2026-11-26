use research_core::{
    AttachmentAdd, ExportFormat, ExportRequest, ExportScope, ImportRequest, Kind, PackageLimits,
    RecordQuery, Workspace,
};
use serde_json::{Value, json};
use std::time::Instant;
use uuid::Uuid;

#[test]
#[ignore = "v0.1.4 A57 full workspace stress fixture"]
fn exchanges_a_complete_large_workspace_with_default_package_limits() {
    let temp = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let source = Workspace::create(temp.path().join("大型科研源"), "规模验收").unwrap();
    let mut categories = Vec::new();
    let mut directions = Vec::new();
    let mut category_batch = Vec::new();
    for index in 0..1000 {
        let id = Uuid::new_v4();
        let (role, parent) = if index < 880 {
            let parent = if (1..20).contains(&index) {
                categories.last().copied()
            } else {
                None
            };
            categories.push(id);
            ("branch", parent)
        } else {
            directions.push(id);
            ("direction", Some(categories[index % categories.len()]))
        };
        let request = json!({"action":"create","kind":"category","id":id,"fields":{
            "title":format!("合成分类 {index}"),"role":role,"parent_id":parent
        }});
        if index % 100 == 0 {
            eprintln!("创建分类 {index}/1000 {:?}", start.elapsed());
        }
        category_batch.push(request);
        if category_batch.len() == 50 {
            source
                .apply_batch(
                    Uuid::new_v4(),
                    json!({"operations":std::mem::take(&mut category_batch)}),
                )
                .unwrap();
        }
    }
    for start_index in (0..5000).step_by(100) {
        let operations=(start_index..start_index+100).map(|index|json!({
            "action":"create","kind":"topic","fields":{
                "title":format!("合成选题 {index}"),"direction_id":directions[index%directions.len()]
            }
        })).collect::<Vec<_>>();
        source
            .apply_batch(Uuid::new_v4(), json!({"operations":operations}))
            .unwrap();
        if start_index % 1000 == 0 {
            eprintln!("创建选题 {}/5000 {:?}", start_index + 100, start.elapsed());
        }
    }
    for start_index in (0..10_000).step_by(200) {
        let operations=(start_index..start_index+200).map(|index|json!({
            "action":"create","kind":"reference","fields":{"title":format!("合成文献 {index}"),"type":"article","doi":format!("10.0000/synthetic.{index}")}
        })).collect::<Vec<_>>();
        source
            .apply_batch(Uuid::new_v4(), json!({"operations":operations}))
            .unwrap();
        if start_index % 2000 == 0 {
            eprintln!("创建文献 {}/10000 {:?}", start_index + 200, start.elapsed());
        }
    }
    let results = source
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            limit: Some(15),
            ..Default::default()
        })
        .unwrap()
        .items;
    let updates:Vec<Value>=results.iter().filter(|item|item.fields.get("personal").and_then(Value::as_bool)!=Some(true)).map(|item|json!({
        "action":"update","id":item.id,"expect_revision":item.revision,
        "expect_body_hash":item.body_hash,"body":"# 合成测试正文\n\n这里是查找词「证据」和公式 $x^2$。"
    })).collect();
    if !updates.is_empty() {
        source
            .apply_batch(Uuid::new_v4(), json!({"operations":updates}))
            .unwrap();
    }
    let attachment = temp.path().join("规模样例.txt");
    std::fs::write(&attachment, "少量合成附件").unwrap();
    source
        .add_attachments(
            Uuid::new_v4(),
            AttachmentAdd {
                paths: vec![attachment],
                owner_id: Some(directions[0]),
                expect_revision: None,
                folder_id: None,
            },
        )
        .unwrap();
    let info = source.info().unwrap();
    assert_eq!(
        (info.category_count, info.topic_count, info.reference_count),
        (1000, 5000, 10000)
    );
    let original = source.doctor().unwrap();
    assert!(original.healthy);
    eprintln!(
        "源工作区完成，{} 个正文 {:?}",
        original.registered_bodies,
        start.elapsed()
    );
    let path = temp.path().join("大型工作区交换.zip");
    let scope = ExportScope {
        personal: true,
        ..Default::default()
    };
    let written = source
        .export_data(ExportRequest {
            path: path.clone(),
            format: ExportFormat::Zip,
            scope,
            limits: PackageLimits::default(),
        })
        .unwrap();
    assert_eq!(written["preview"]["default_limits_supported"], true);
    assert!(written["preview"]["entries"].as_u64().unwrap() > 65_535);
    eprintln!(
        "ZIP64 导出完成 {} 个条目 {:?}",
        written["preview"]["entries"],
        start.elapsed()
    );
    let target = Workspace::create(temp.path().join("大型科研目标"), "接收验收").unwrap();
    let import: ImportRequest = serde_json::from_value(
        json!({"path":path,"adopt_current_evaluation":true,"adopt_content_template":true}),
    )
    .unwrap();
    let preview = target.preview_import(import.clone()).unwrap();
    eprintln!("导入预览完成 {:?}", start.elapsed());
    target
        .apply_import(
            Uuid::new_v4(),
            import,
            preview["plan"].as_str().unwrap().into(),
        )
        .unwrap();
    let restored = target.info().unwrap();
    assert_eq!(
        (
            restored.category_count,
            restored.topic_count,
            restored.reference_count
        ),
        (1000, 5000, 10000)
    );
    let verified = target.doctor().unwrap();
    assert!(verified.healthy);
    assert_eq!(verified.registered_bodies, original.registered_bodies);
    for item in results {
        assert_eq!(
            source.markdown(item.id).unwrap().body,
            target.markdown(item.id).unwrap().body
        );
    }
    eprintln!("A57 全量往返及工作区校验通过 {:?}", start.elapsed());
}

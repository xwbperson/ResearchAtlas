use research_core::{ImportRequest, TaskOptions, Workspace};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

fn direction(workspace: &Workspace, id: Uuid, name: &str) {
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"create","kind":"category","id":id,"fields":{"role":"direction","title":name}}
    ]})).unwrap();
}

fn result_package(
    path: &Path,
    workspace: Uuid,
    task: Uuid,
    root: Uuid,
    actual_direction: Uuid,
    title: &str,
) {
    std::fs::create_dir(path).unwrap();
    let manifest = json!({
        "format":"research-topic-package", "schema_version":"1.0",
        "package_id":Uuid::new_v4(), "package_type":"direction", "title":"选题返回",
        "created_at":"2026-11-26T00:00:00Z", "source":{"kind":"ai","task_id":task},
        "source_workspace_id":workspace, "roots":[{"id":root}],
        "target_hint":null, "records_file":"records.json", "omitted":[],
    });
    let records = json!({"records":[
        {"record_key":"candidate","kind":"topic","op":"create","fields":{"title":title,"direction":{"id":actual_direction}}}
    ]});
    std::fs::write(
        path.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::write(
        path.join("records.json"),
        serde_json::to_vec_pretty(&records).unwrap(),
    )
    .unwrap();
}

fn request(value: Value) -> ImportRequest {
    serde_json::from_value(value).unwrap()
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
}

use research_core::{TaskOptions, Workspace, public_schema};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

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
    let direction = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":direction,"kind":"category","fields":{"role":"direction","title":"示例方向"}}
    ]})).unwrap();
    let options: TaskOptions =
        serde_json::from_value(json!({"target_id":direction,"create_topics":true})).unwrap();
    let task = ws.register_task(Uuid::new_v4(), options).unwrap();
    let task_value = serde_json::to_value(task.payload).unwrap();
    let schema = public_schema(Some("task")).unwrap();
    let validator = jsonschema::options()
        .should_validate_formats(true)
        .build(&schema)
        .unwrap();
    validator.validate(&task_value).unwrap();
    assert!(
        ws.root()
            .join("specifications/records.schema.json")
            .is_file()
    );
}

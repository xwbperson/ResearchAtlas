use research_core::{Kind, RecordQuery, TreeQuery, Workspace, dispatch};
use serde_json::{Value, json};
use uuid::Uuid;

fn change(workspace: &Workspace, operations: Vec<Value>) {
    workspace
        .apply_batch(Uuid::new_v4(), json!({"operations":operations}))
        .unwrap();
}

fn category(id: Uuid, title: &str, role: &str, parent: Option<Uuid>) -> Value {
    json!({"action":"create","kind":"category","id":id,
        "fields":{"title":title,"role":role,"parent_id":parent}})
}

#[test]
fn batch_tree_move_keeps_ids_and_reorders_visible_and_archived_siblings_atomically() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("项目"), "分类树移动").unwrap();
    let [
        source,
        target,
        block,
        branch,
        nested,
        topic,
        direction,
        other,
        other_topic,
        archived,
        last,
    ] = std::array::from_fn(|_| Uuid::new_v4());
    change(
        &workspace,
        vec![
            category(source, "来源", "branch", None),
            category(target, "目标", "branch", None),
            category(block, "A 已有", "direction", Some(target)),
            category(archived, "B 归档", "direction", Some(target)),
            category(last, "C 已有", "direction", Some(target)),
            category(branch, "待移动分类", "branch", Some(source)),
            category(nested, "下级方向", "direction", Some(branch)),
            category(direction, "待移动方向", "direction", Some(source)),
            category(other, "其他方向", "direction", Some(source)),
            json!({"action":"create","kind":"topic","id":topic,"fields":{"title":"下级选题","direction_id":nested}}),
            json!({"action":"create","kind":"topic","id":other_topic,"fields":{"title":"独立选题","direction_id":other}}),
        ],
    );
    change(
        &workspace,
        vec![json!({"action":"archive","id":archived,"archived":true,
        "expect_revision":workspace.record(archived).unwrap().revision})],
    );
    let section = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    change(
        &workspace,
        vec![
            json!({"action":"update","id":section.id,"expect_revision":section.revision,
        "expect_body_hash":section.body_hash,"body":"合成正文"} ),
        ],
    );
    let saved = workspace.markdown(section.id).unwrap();
    let request = json!({"ids":[branch,nested,direction],"parent_id":target,"anchor":{"id":block,"side":"after"}});
    let before = workspace.info().unwrap();
    let preview = dispatch(
        &workspace,
        "category tree-move-preview",
        json!({"move":request}),
    )
    .unwrap();
    assert_eq!(workspace.info().unwrap(), before);
    assert_eq!(preview["inherited_count"], 1);
    assert_eq!(preview["affected"][0]["id"], json!(branch));
    assert_eq!(preview["affected"][0]["descendants"], 2);
    assert!(
        preview["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == json!(archived))
    );

    let wrong_parent = dispatch(
        &workspace,
        "category tree-move-preview",
        json!({"move":{
            "ids":[branch],"parent_id":nested
        }}),
    )
    .unwrap_err();
    assert_eq!(wrong_parent.code, "INVALID_PARENT");
    let mixed = dispatch(
        &workspace,
        "category tree-move-preview",
        json!({"move":{
            "ids":[branch,other_topic],"parent_id":target
        }}),
    )
    .unwrap_err();
    assert_eq!(mixed.code, "INVALID_PARENT");
    let misplaced_anchor = dispatch(
        &workspace,
        "category tree-move-preview",
        json!({"move":{
            "ids":[branch],"parent_id":target,"anchor":{"id":other,"side":"before"}
        }}),
    )
    .unwrap_err();
    assert_eq!(misplaced_anchor.code, "INVALID_PARENT");

    let commit = |preview: &Value, operation: Uuid| {
        dispatch(
            &workspace,
            "category tree-move-apply",
            json!({"move":request,
            "plan":preview["plan"],"expect_workspace_revision":preview["workspace_revision"],"operation_id":operation}),
        )
    };
    change(
        &workspace,
        vec![category(Uuid::new_v4(), "其他根节点", "branch", None)],
    );
    assert_eq!(
        commit(&preview, Uuid::new_v4()).unwrap_err().code,
        "PLAN_STALE"
    );
    assert_eq!(workspace.record(branch).unwrap().scope_id, Some(source));
    let fresh = dispatch(
        &workspace,
        "category tree-move-preview",
        json!({"move":request}),
    )
    .unwrap();
    let operation = Uuid::new_v4();
    let result = commit(&fresh, operation).unwrap();
    assert_eq!(commit(&fresh, operation).unwrap(), result);
    let tree = workspace
        .tree(TreeQuery {
            root: Some(target),
            depth: Some(1),
            include_archived: true,
        })
        .unwrap();
    let ordered: Vec<_> = tree
        .iter()
        .filter(|entry| entry.depth == 1)
        .map(|entry| entry.record.id)
        .collect();
    assert_eq!(ordered, [block, branch, direction, archived, last]);
    assert!(workspace.record(archived).unwrap().archived_at.is_some());
    assert_eq!(workspace.record(nested).unwrap().scope_id, Some(branch));
    assert_eq!(workspace.record(topic).unwrap().scope_id, Some(nested));
    let after = workspace.markdown(section.id).unwrap();
    assert_eq!(after.body, saved.body);
    assert_eq!(after.record.body_path, saved.record.body_path);
    assert_eq!(after.record.body_hash, saved.record.body_hash);
    assert_eq!(
        dispatch(
            &workspace,
            "category tree-move-preview",
            json!({"move":request})
        )
        .unwrap_err()
        .code,
        "NO_CHANGES"
    );
}

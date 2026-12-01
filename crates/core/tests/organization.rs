use research_core::{Kind, RecordQuery, Workspace, dispatch};
use serde_json::{Value, json};
use uuid::Uuid;
mod common;

fn setup() -> (tempfile::TempDir, Workspace) {
    let root = tempfile::tempdir().unwrap();
    let ws = Workspace::create(root.path().join("科研"), "组织测试").unwrap();
    (root, ws)
}

#[test]
fn link_selected_references_uses_current_workspace_state() {
    let (_root, ws) = setup();
    let branch = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let available = Uuid::new_v4();
    let archived = Uuid::new_v4();
    let previously_linked = Uuid::new_v4();
    let missing = Uuid::new_v4();
    let old_link = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","id":branch,"kind":"category","fields":{"title":"分类","role":"branch"}},
        {"action":"create","id":direction,"kind":"category","fields":{"title":"方向","role":"direction","parent_id":branch}},
        {"action":"create","id":available,"kind":"reference","fields":{"title":"活动文献","type":"article"}},
        {"action":"create","id":archived,"kind":"reference","fields":{"title":"归档文献","type":"article"}},
        {"action":"create","id":previously_linked,"kind":"reference","fields":{"title":"旧关联文献","type":"article"}},
        {"action":"create","id":old_link,"kind":"relation","fields":{"relation_type":"reference_link",
            "from_id":direction,"from_type":"category","to_id":previously_linked,"to_type":"reference","note":"旧说明"}}
    ]})).unwrap();
    let archive = |id| {
        ws.apply_batch(Uuid::new_v4(), json!({"operations":[
            {"action":"archive","id":id,"expect_revision":ws.record(id).unwrap().revision,"archived":true}
        ]})).unwrap();
    };
    archive(archived);
    archive(old_link);

    let request = json!({"owner_id":direction,"operation_id":Uuid::new_v4(),
        "reference_ids":[available, archived, previously_linked, missing, available]});
    let result = dispatch(&ws, "reference link-many", request.clone()).unwrap();
    assert_eq!(result["data"]["created"].as_array().unwrap().len(), 1);
    assert_eq!(result["data"]["archived_references"], json!([archived]));
    assert_eq!(result["data"]["archived_links"], json!([previously_linked]));
    assert_eq!(result["data"]["unavailable"], json!([missing]));
    assert_eq!(ws.record(old_link).unwrap().fields["note"], "旧说明");
    assert_eq!(
        dispatch(&ws, "reference link-many", request).unwrap(),
        result
    );
    let reuse = dispatch(
        &ws,
        "reference link-many",
        json!({"owner_id":direction,"reference_ids":[available]}),
    )
    .unwrap();
    assert_eq!(reuse["data"]["existing"], json!([available]));
    assert_eq!(reuse["changed"], false);

    archive(branch);
    let before = ws.info().unwrap().workspace_revision;
    let failure = dispatch(
        &ws,
        "reference link-many",
        json!({"owner_id":direction,"reference_ids":[available]}),
    )
    .unwrap_err();
    assert_eq!(failure.code, "INVALID_PARENT");
    assert_eq!(ws.info().unwrap().workspace_revision, before);
}

#[test]
fn role_conversion_rewrites_cross_links_even_for_recoverable_topics() {
    let (_root, ws) = setup();
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let topic = Uuid::new_v4();
    let edge = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":first,"kind":"category","fields":{"role":"direction","title":"方向一"}},
        {"action":"create","id":second,"kind":"category","fields":{"role":"direction","title":"方向二"}},
        {"action":"create","id":topic,"kind":"topic","fields":{"title":"具体选题","direction_id":first}},
        {"action":"create","id":edge,"kind":"relation","fields":{"relation_type":"secondary_direction","from_id":topic,"from_type":"topic","to_id":second,"to_type":"category","note":"共享依据"}}
    ]})).unwrap();
    let graph = |root: Uuid| {
        dispatch(
            &ws,
            "relation graph",
            json!({"root":root,"limit":10,"hops":1}),
        )
        .unwrap()
    };
    assert_eq!(graph(second)["edges"][0]["id"], json!(edge));
    let tree = ws.tree(Default::default()).unwrap();
    assert_eq!(
        tree.iter().filter(|entry| entry.record.id == topic).count(),
        1
    );
    assert_eq!(ws.record(topic).unwrap().scope_id, Some(first));
    let revision = ws.info().unwrap().workspace_revision;
    ws.apply_batch(Uuid::new_v4(),json!({"expect_workspace_revision":revision,"operations":[
        {"action":"delete","id":topic,"expect_revision":ws.record(topic).unwrap().revision,"confirmed":true}
    ]})).unwrap();
    assert!(graph(second)["edges"].as_array().unwrap().is_empty());
    for (role, relation_type) in [
        ("branch", "secondary_category"),
        ("direction", "secondary_direction"),
    ] {
        let revision = ws.record(second).unwrap().revision;
        let batch = |expected: Value, confirmed: bool| {
            json!({"expect_workspace_revision":expected,"operations":[
                {"action":"convert","id":second,"expect_revision":revision,"role":role,"confirmed":confirmed}
            ]})
        };
        let preview = ws.preview_batch(batch(Value::Null, false)).unwrap();
        let effects = &preview["results"][0]["relations"];
        assert_eq!(effects[0]["id"], json!(edge));
        assert_eq!(effects[0]["recoverable_endpoint"], true);
        ws.apply_batch(
            Uuid::new_v4(),
            batch(preview["workspace_revision"].clone(), true),
        )
        .unwrap();
        assert_eq!(
            ws.record(edge).unwrap().fields["relation_type"],
            relation_type
        );
        assert_eq!(ws.record(edge).unwrap().fields["note"], "共享依据");
    }
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"restore","id":topic,"expect_revision":ws.record(topic).unwrap().revision,"descendants":true}
    ]})).unwrap();
    assert_eq!(graph(second)["edges"][0]["id"], json!(edge));
    soft_delete(&ws, edge);
    assert!(graph(second)["edges"].as_array().unwrap().is_empty());
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn a_new_content_template_version_binds_only_on_confirmation_and_preserves_the_body() {
    let (_root, ws) = setup();
    let direction = Uuid::new_v4();
    let template = Uuid::new_v4();
    let define = |version, sections| {
        dispatch(
            &ws,
            "template create-version",
            json!({"template":{
                "id":template,"version":version,"kind":"content","title":"两个跟踪键","applicable_to":["direction"],
                "definition":{"sections":sections}
            }}),
        )
    };
    let spec = |key, title| json!({"key":key,"title":title,"tracked":true,"personal":false});
    let v1 = json!([spec("overview", "概述"), spec("frontier", "前沿")]);
    define(1, v1.clone()).unwrap();
    assert!(
        define(
            2,
            json!([spec("overview", "重复一"), spec("overview", "重复二")])
        )
        .is_err()
    );
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":direction,"kind":"category","fields":{"role":"direction","title":"模板试验方向", "content_template_id":template,"content_template_version":1}}
    ]})).unwrap();
    let sections = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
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
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"update","id":overview.id,
        "expect_revision":overview.revision,"expect_body_hash":overview.body_hash,"body":"有正文的已整理板块",
        "fields":{"content_status":"organized","title":"自定义概述名称","sort_order":5}}]})).unwrap();
    let saved = ws.markdown(overview.id).unwrap();
    define(
        2,
        json!([spec("overview", "新概述名称"), spec("next", "新跟踪板块")]),
    )
    .unwrap();
    let progress = ws.content_progress(direction).unwrap();
    assert_eq!(progress["version"], 1);
    assert_eq!(progress["ratio"], 0.5);
    soft_delete(&ws, frontier.id);
    assert_eq!(ws.content_progress(direction).unwrap()["ratio"], 0.5);
    let action = |confirmed: bool| {
        json!({"action":"apply_template","id":direction,"expect_revision":ws.record(direction).unwrap().revision,
        "template_id":template,"template_version":2,"confirmed":confirmed})
    };
    let preview = ws
        .preview_batch(json!({"operations":[action(false)]}))
        .unwrap();
    let displayed = dispatch(
        &ws,
        "template application-preview",
        json!({
            "owner_id":direction,"template_id":template,"template_version":2
        }),
    )
    .unwrap();
    assert_eq!(
        displayed["owner_revision"],
        json!(ws.record(direction).unwrap().revision)
    );
    assert_eq!(
        displayed["workspace_revision"],
        preview["workspace_revision"]
    );
    assert_eq!(
        displayed["progress_before"],
        preview["results"][0]["progress_before"]
    );
    assert_eq!(
        displayed["progress_after"],
        preview["results"][0]["progress_after"]
    );
    assert_eq!(displayed["sections"][0]["previous_title"], "自定义概述名称");
    assert_eq!(displayed["sections"][0]["order_changed"], true);
    assert_eq!(displayed["sections"][1]["action"], "created");
    assert_eq!(ws.content_progress(direction).unwrap()["version"], 1);
    ws.apply_batch(Uuid::new_v4(),json!({"expect_workspace_revision":preview["workspace_revision"],"operations":[action(true)]})).unwrap();
    assert_eq!(ws.content_progress(direction).unwrap()["version"], 2);
    assert_eq!(ws.markdown(overview.id).unwrap().body, saved.body);
    assert_eq!(ws.record(overview.id).unwrap().title(), "新概述名称");
}

fn soft_delete(workspace: &Workspace, id: Uuid) {
    let mut item =
        json!({"action":"delete","id":id,"expect_revision":workspace.record(id).unwrap().revision});
    let preview = workspace
        .preview_batch(json!({"operations":[item]}))
        .unwrap();
    item["confirmed"] = json!(true);
    if let Some(token) = preview["results"][0].get("attachment_usage_token") {
        item["attachment_usage_token"] = token.clone();
    }
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"expect_workspace_revision":preview["workspace_revision"],"operations":[item]}),
        )
        .unwrap();
}

#[test]
fn recycling_topic_keeps_shared_papers_and_restores_owned_links_and_folders() {
    let (root, ws) = setup();
    let [
        direction,
        first,
        second,
        paper,
        first_link,
        second_link,
        evidence,
        folder,
        nested,
    ] = std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"方向"}},
        {"action":"create","kind":"topic","id":first,"fields":{"title":"待删除选题","direction_id":direction}},
        {"action":"create","kind":"topic","id":second,"fields":{"title":"共享文献的选题","direction_id":direction}},
        {"action":"create","kind":"reference","id":paper,"fields":{"title":"共享文献","type":"article"}},
        {"action":"create","kind":"relation","id":first_link,"fields":{"relation_type":"reference_link","from_type":"topic","from_id":first,"to_type":"reference","to_id":paper}},
        {"action":"create","kind":"relation","id":second_link,"fields":{"relation_type":"reference_link","from_type":"topic","from_id":second,"to_type":"reference","to_id":paper}},
        {"action":"create","kind":"reference_evidence","id":evidence,"fields":{"relation_id":first_link,"purpose":"研究依据"}},
        {"action":"create","kind":"attachment_folder","id":folder,"fields":{"title":"资料","owner_id":first,"owner_type":"topic"}},
        {"action":"create","kind":"attachment_folder","id":nested,"fields":{"title":"子目录","owner_id":first,"owner_type":"topic","parent_folder_id":folder}}
    ]})).unwrap();
    let path = root.path().join("资料.txt");
    std::fs::write(&path, "共享附件内容").unwrap();
    ws.add_attachments(
        Uuid::new_v4(),
        research_core::AttachmentAdd {
            paths: vec![path],
            owner_id: Some(first),
            folder_id: Some(nested),
            expect_revision: None,
        },
    )
    .unwrap();
    let attachment = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0)
        .id;
    let attachment_link = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(first),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.fields["relation_type"] == "attachment_link")
        .unwrap()
        .id;

    soft_delete(&ws, first);
    let batch = ws.record(first).unwrap().delete_batch_id.unwrap();
    for id in [first_link, evidence, folder, nested, attachment_link] {
        assert_eq!(ws.record(id).unwrap().delete_batch_id, Some(batch));
    }
    for id in [second, second_link, paper, attachment] {
        assert!(ws.record(id).unwrap().deleted_at.is_none());
    }
    let roots = ws
        .list_records(RecordQuery {
            deleted_only: true,
            trash_roots_only: true,
            limit: Some(100),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(
        roots
            .iter()
            .filter(|item| item.delete_batch_id == Some(batch))
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        vec![first]
    );

    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"restore","id":first,
        "expect_revision":ws.record(first).unwrap().revision,"descendants":true}]}),
    )
    .unwrap();
    for id in [
        first,
        first_link,
        evidence,
        folder,
        nested,
        attachment_link,
        paper,
        second_link,
        attachment,
    ] {
        assert!(ws.record(id).unwrap().deleted_at.is_none());
    }
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn permanently_purging_reference_removes_its_identifier_index() {
    let (_root, ws) = setup();
    let paper = Uuid::new_v4();
    let second = Uuid::new_v4();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"create","kind":"reference","id":paper,
        "fields":{"title":"待清理文献","type":"article","doi":"10.0000/purged"}},
        {"action":"create","kind":"reference","id":second,"fields":{"title":"同批另一篇","type":"article"}}]}),
    )
    .unwrap();
    let batch = Uuid::new_v4();
    let mut operations: Vec<_> = [paper, second].into_iter().map(|id| {
        json!({"action":"delete","id":id,"expect_revision":ws.record(id).unwrap().revision})
    }).collect();
    let preview = ws.preview_batch(json!({"operations":operations})).unwrap();
    for operation in &mut operations {
        operation["confirmed"] = json!(true);
    }
    ws.apply_batch(
        batch,
        json!({"expect_workspace_revision":preview["workspace_revision"],"operations":operations}),
    )
    .unwrap();
    let plan = serde_json::to_value(ws.preview_trash_purge(batch).unwrap()).unwrap();
    assert_eq!(plan["blockers"], json!([]));
    let items = plan["items"].as_array().unwrap();
    let roots: Vec<_> = items
        .iter()
        .filter(|item| item["is_root"] == true)
        .collect();
    assert_eq!(roots.len(), 2);
    for id in [paper, second] {
        assert!(roots.iter().any(|item| item["id"] == json!(id)));
    }
    assert!(
        items
            .iter()
            .filter(|item| item["is_root"] == false)
            .all(|item| item["kind"] == "section")
    );
    ws.apply_trash_purge(
        Uuid::new_v4(),
        batch,
        plan["workspace_revision"].as_i64().unwrap(),
        "永久清理",
    )
    .unwrap();
    assert_eq!(ws.record(paper).unwrap_err().code, "RECORD_NOT_FOUND");
    assert_eq!(ws.record(second).unwrap_err().code, "RECORD_NOT_FOUND");
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn trash_roots_hide_only_descendants_deleted_with_their_parent() {
    let (_root, ws) = setup();
    let direction = Uuid::new_v4();
    let topic = Uuid::from_u128(u128::MAX);
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[
            {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"方向"}},
            {"action":"create","kind":"topic","id":topic,"fields":{"title":"11","direction_id":direction}}
        ]}),
    )
    .unwrap();
    let sections = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(sections.len(), 15);
    let independent = sections[0].id;
    soft_delete(&ws, independent);
    soft_delete(&ws, topic);
    rusqlite::Connection::open(ws.root().join("data/workspace.sqlite"))
        .unwrap()
        .execute(
            "UPDATE records SET deleted_at='2000-01-01T00:00:00.000Z' WHERE id=?1",
            [independent.to_string()],
        )
        .unwrap();

    let list = |roots_only, limit, cursor| {
        ws.list_records(RecordQuery {
            deleted_only: true,
            include_archived: true,
            trash_roots_only: roots_only,
            limit: Some(limit),
            cursor,
            ..Default::default()
        })
        .unwrap()
    };
    let first = list(true, 1, None);
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].id, topic);
    assert_eq!(first.next_cursor, Some(first.items[0].id));
    let second = list(true, 1, first.next_cursor);
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.next_cursor, None);
    let roots: std::collections::BTreeSet<_> = [first.items[0].id, second.items[0].id]
        .into_iter()
        .collect();
    assert_eq!(roots, [topic, independent].into_iter().collect());
    assert_eq!(list(false, 20, None).items.len(), 16);

    let restore = |descendants| {
        json!({"operations":[{"action":"restore","id":topic,
            "expect_revision":ws.record(topic).unwrap().revision,"descendants":descendants}]})
    };
    let preview = ws.preview_batch(restore(true)).unwrap();
    let changes = preview["changes"].as_array().unwrap();
    for section in &sections {
        assert_eq!(
            changes
                .iter()
                .any(|change| change["id"] == json!(section.id)),
            section.id != independent
        );
    }
    ws.apply_batch(Uuid::new_v4(), restore(false)).unwrap();
    assert_eq!(list(true, 20, None).items.len(), 15);
}

#[test]
fn deleting_and_restoring_a_topic_moves_its_saved_markdown_with_it() {
    let (_root, ws) = setup();
    let direction = Uuid::new_v4();
    let topic = Uuid::new_v4();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[
            {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"方向"}},
            {"action":"create","kind":"topic","id":topic,"fields":{"title":"11","direction_id":direction}}
        ]}),
    )
    .unwrap();
    let section = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let body = "# 调研正文\n\n随选题删除和恢复。\n";
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"update","id":section.id,"expect_revision":section.revision,
            "expect_body_hash":null,"fields":{},"body":body}]}),
    )
    .unwrap();
    let active = ws.record(section.id).unwrap().body_path.unwrap();
    let active_file = ws.root().join(&active);
    let activity = || {
        dispatch(
            &ws,
            "workspace home-activity",
            json!({"visited_ids":[section.id]}),
        )
        .unwrap()
    };
    assert!(
        activity()["modified"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["record"]["id"] == json!(section.id))
    );
    soft_delete(&ws, topic);
    let deleted = ws.record(section.id).unwrap();
    let trash = deleted.body_path.unwrap();
    assert!(trash.starts_with("content/trash/topics/"));
    assert!(!active_file.exists());
    assert_eq!(
        std::fs::read_to_string(ws.root().join(&trash)).unwrap(),
        body
    );
    assert!(ws.doctor().unwrap().healthy);

    let restore = Uuid::new_v4();
    ws.apply_batch(
        restore,
        json!({"operations":[{"action":"restore","id":topic,
        "expect_revision":ws.record(topic).unwrap().revision,"descendants":true}]}),
    )
    .unwrap();
    assert_eq!(
        ws.record(section.id).unwrap().body_path.as_deref(),
        Some(active.as_str())
    );
    assert_eq!(std::fs::read_to_string(&active_file).unwrap(), body);
    assert!(!ws.root().join(&trash).exists());
    let restored_activity = activity();
    let modified = restored_activity["modified"].as_array().unwrap();
    assert!(
        modified
            .iter()
            .any(|row| row["record"]["id"] == json!(topic))
    );
    assert!(
        modified
            .iter()
            .all(|row| row["record"]["kind"] != "section")
    );
    assert_eq!(
        restored_activity["visited"][0]["record"]["id"],
        json!(section.id)
    );

    let checked = dispatch(&ws, "history preview-undo", json!({"batch_id":restore})).unwrap();
    dispatch(
        &ws,
        "history undo",
        json!({
            "batch_id":restore,"operation_id":Uuid::new_v4(),
            "expect_workspace_revision":checked["workspace_revision"],"confirmed":true
        }),
    )
    .unwrap();
    assert!(!active_file.exists());
    assert_eq!(
        std::fs::read_to_string(ws.root().join(&trash)).unwrap(),
        body
    );
    assert!(ws.doctor().unwrap().healthy);

    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"restore","id":topic,
        "expect_revision":ws.record(topic).unwrap().revision,"descendants":true}]}),
    )
    .unwrap();
    let current = ws.record(section.id).unwrap();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"update","id":section.id,"expect_revision":current.revision,
        "expect_body_hash":current.body_hash,"body":"恢复后重新编辑"}]}),
    )
    .unwrap();
    assert!(
        activity()["modified"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["record"]["id"] == json!(section.id))
    );
}

#[test]
fn unclassified_keeps_subtrees_and_topic_content_when_deleting_a_category() {
    let (_root, ws) = setup();
    let loose = Uuid::new_v4();
    dispatch(
        &ws,
        "topic create",
        json!({"id":loose,"fields":{"title":"待整理选题"},"unclassified":true}),
    )
    .unwrap();
    let staging_direction = ws.record(loose).unwrap().scope_id.unwrap();
    let staging_root = ws.record(staging_direction).unwrap().scope_id.unwrap();
    assert_eq!(ws.record(staging_direction).unwrap().title(), "待归类选题");
    assert_eq!(ws.record(staging_root).unwrap().title(), "未分类");
    assert_eq!(ws.record(staging_root).unwrap().scope_id, None);

    let parent = Uuid::new_v4();
    let branch = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let topic = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":parent,"fields":{"role":"branch","title":"待删除分类"}},
        {"action":"create","kind":"category","id":branch,"fields":{"role":"branch","title":"子分类","parent_id":parent}},
        {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"原方向","parent_id":branch}},
        {"action":"create","kind":"topic","id":topic,"fields":{"title":"待整理选题","direction_id":direction}}
    ]})).unwrap();
    let section = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let body = "# 保留的调研正文\n";
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"update","id":section.id,
        "expect_revision":section.revision,"expect_body_hash":section.body_hash,"fields":{},"body":body}]})).unwrap();
    let remove = |id| {
        let operation = json!({"action":"delete","id":id,"expect_revision":ws.record(id).unwrap().revision,
            "confirmed":true,"keep_children_unclassified":true});
        let preview = ws.preview_batch(json!({"operations":[operation]}))?;
        ws.apply_batch(Uuid::new_v4(), json!({"expect_workspace_revision":preview["workspace_revision"],"operations":[operation]}))
    };

    remove(parent).unwrap();
    assert!(ws.record(parent).unwrap().deleted_at.is_some());
    assert_eq!(ws.record(branch).unwrap().scope_id, Some(staging_root));
    assert_eq!(ws.record(direction).unwrap().scope_id, Some(branch));
    assert_eq!(ws.record(topic).unwrap().scope_id, Some(direction));
    assert_eq!(
        remove(direction).unwrap_err().code,
        "UNCLASSIFIED_NAME_CONFLICT"
    );
    assert!(ws.record(direction).unwrap().deleted_at.is_none());
    assert_eq!(ws.record(topic).unwrap().scope_id, Some(direction));

    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"update","id":topic,
        "expect_revision":ws.record(topic).unwrap().revision,"fields":{"title":"要保留的选题"}}]}),
    )
    .unwrap();
    remove(direction).unwrap();
    assert!(ws.record(direction).unwrap().deleted_at.is_some());
    assert!(ws.record(topic).unwrap().deleted_at.is_none());
    assert_eq!(ws.record(topic).unwrap().scope_id, Some(staging_direction));
    assert_eq!(ws.markdown(section.id).unwrap().body.as_deref(), Some(body));

    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"restore","id":direction,
        "expect_revision":ws.record(direction).unwrap().revision,"descendants":true}]}),
    )
    .unwrap();
    assert_eq!(ws.record(direction).unwrap().scope_id, Some(branch));
    assert_eq!(ws.record(topic).unwrap().scope_id, Some(staging_direction));
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn a_deleted_topic_can_restore_to_unclassified_with_its_body_and_references() {
    let (root, ws) = setup();
    let [direction, topic, paper, link] = std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"原方向"}},
        {"action":"create","kind":"topic","id":topic,"fields":{"title":"待恢复选题","direction_id":direction}},
        {"action":"create","kind":"reference","id":paper,"fields":{"title":"共享文献","type":"article"}},
        {"action":"create","kind":"relation","id":link,"fields":{"relation_type":"reference_link","from_id":topic,"from_type":"topic","to_id":paper,"to_type":"reference"}}
    ]})).unwrap();
    let section = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let body = "# 保存的正文\n";
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":section.id,"expect_revision":section.revision,"expect_body_hash":null,"body":body}
    ]})).unwrap();
    let original_body = ws.record(section.id).unwrap().body_path.unwrap();
    soft_delete(&ws, topic);
    assert!(ws.record(paper).unwrap().deleted_at.is_none());
    soft_delete(&ws, paper);
    soft_delete(&ws, direction);
    let deleted = ws.record(topic).unwrap();
    let request = json!({"id":topic,"expect_revision":deleted.revision,"descendants":true});
    assert_eq!(
        dispatch(&ws, "topic restore", request.clone())
            .unwrap_err()
            .code,
        "INVALID_PARENT"
    );
    let mut request = request;
    request["unclassified"] = json!(true);
    let trash_body = ws
        .root()
        .join(ws.record(section.id).unwrap().body_path.unwrap());
    let detached = root.path().join("待复原正文.md");
    std::fs::rename(&trash_body, &detached).unwrap();
    let before = ws.info().unwrap();
    assert!(dispatch(&ws, "topic restore", request.clone()).is_err());
    assert_eq!(ws.info().unwrap(), before);
    assert!(ws.tree(Default::default()).unwrap().is_empty());
    assert_eq!(ws.record(topic).unwrap(), deleted);
    std::fs::rename(detached, &trash_body).unwrap();

    dispatch(&ws, "topic restore", request).unwrap();
    let restored = ws.record(topic).unwrap();
    let staging = ws.record(restored.scope_id.unwrap()).unwrap();
    assert_eq!(staging.title(), "待归类选题");
    assert_eq!(
        ws.record(staging.scope_id.unwrap()).unwrap().title(),
        "未分类"
    );
    assert!(ws.record(direction).unwrap().deleted_at.is_some());
    let deleted_paper = ws.record(paper).unwrap();
    assert!(deleted_paper.deleted_at.is_some());
    assert!(ws.record(link).unwrap().deleted_at.is_none());
    assert_eq!(
        ws.record(section.id).unwrap().body_path.as_deref(),
        Some(original_body.as_str())
    );
    assert_eq!(
        std::fs::read_to_string(ws.root().join(original_body)).unwrap(),
        body
    );
    assert!(!trash_body.exists());
    assert!(ws.doctor().unwrap().healthy);
    let materials = || dispatch(&ws, "relation materials", json!({"owner_id":topic})).unwrap();
    assert_eq!(materials()["items"], json!([]));
    dispatch(
        &ws,
        "reference restore",
        json!({"id":paper,"expect_revision":deleted_paper.revision,"descendants":true}),
    )
    .unwrap();
    let visible = materials();
    assert_eq!(visible["items"].as_array().unwrap().len(), 1);
    assert_eq!(visible["items"][0]["link"]["id"], json!(link));
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn restoring_a_topic_to_its_former_secondary_direction_keeps_only_the_confirmed_link_in_trash() {
    let (_root, ws) = setup();
    let [original, target, other, topic, redundant, retained] =
        std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":original,"fields":{"role":"direction","title":"原方向"}},
        {"action":"create","kind":"category","id":target,"fields":{"role":"direction","title":"新主方向"}},
        {"action":"create","kind":"category","id":other,"fields":{"role":"direction","title":"另一方向"}},
        {"action":"create","kind":"topic","id":topic,"fields":{"title":"选题","direction_id":original}},
        {"action":"create","kind":"relation","id":redundant,"fields":{"relation_type":"secondary_direction","from_id":topic,"from_type":"topic","to_id":target,"to_type":"category","note":"保留交叉关联的说明"}},
        {"action":"create","kind":"relation","id":retained,"fields":{"relation_type":"secondary_direction","from_id":topic,"from_type":"topic","to_id":other,"to_type":"category"}}
    ]})).unwrap();
    soft_delete(&ws, topic);
    let deleted = ws.record(topic).unwrap();
    let kept = ws.record(redundant).unwrap();
    let mut request = json!({"id":topic,"expect_revision":deleted.revision,"descendants":true,"parent_id":target});
    let conflict = dispatch(&ws, "topic restore", request.clone()).unwrap_err();
    assert_eq!(conflict.code, "RESTORE_DIRECTION_CONFLICT");
    assert_eq!(conflict.details["relation_id"], json!(redundant));
    request["keep_in_trash_relation_id"] = json!(retained);
    assert!(dispatch(&ws, "topic restore", request.clone()).is_err());
    assert_eq!(ws.record(topic).unwrap(), deleted);

    request["keep_in_trash_relation_id"] = json!(redundant);
    dispatch(&ws, "topic restore", request).unwrap();
    assert_eq!(ws.record(topic).unwrap().scope_id, Some(target));
    assert!(ws.record(retained).unwrap().deleted_at.is_none());
    assert_eq!(ws.record(redundant).unwrap(), kept);
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn a_deleted_branch_can_restore_to_root_after_its_former_parent_is_deleted() {
    let (_root, ws) = setup();
    let parent = Uuid::new_v4();
    let branch = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let topic = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":parent,"fields":{"role":"branch","title":"已删除的上级"}},
        {"action":"create","kind":"category","id":branch,"fields":{"role":"branch","title":"恢复分支","parent_id":parent}},
        {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"分支方向","parent_id":branch}},
        {"action":"create","kind":"topic","id":topic,"fields":{"title":"下属选题","direction_id":direction}}
    ]})).unwrap();
    soft_delete(&ws, parent);
    let original = ws.record(branch).unwrap();
    let restore = |id, to_root, parent_id| {
        json!({"operations":[
            {"action":"restore","id":id,"expect_revision":ws.record(id).unwrap().revision,
             "parent_id":parent_id,"to_root":to_root,"descendants":true}
        ]})
    };
    assert_eq!(
        ws.preview_batch(restore(branch, false, None))
            .unwrap_err()
            .code,
        "INVALID_PARENT"
    );
    assert_eq!(
        ws.preview_batch(restore(branch, true, Some(parent)))
            .unwrap_err()
            .code,
        "INVALID_INPUT"
    );
    assert_eq!(
        ws.preview_batch(restore(topic, true, None))
            .unwrap_err()
            .code,
        "INVALID_PARENT"
    );
    let mut request = restore(branch, true, None);
    let preview = ws.preview_batch(request.clone()).unwrap();
    assert_eq!(ws.record(branch).unwrap(), original);
    assert!(
        preview["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == json!(topic))
    );
    request["expect_workspace_revision"] = preview["workspace_revision"].clone();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[
            {"action":"create","kind":"category","fields":{"role":"branch","title":"并发编辑"}}
        ]}),
    )
    .unwrap();
    assert_eq!(
        ws.apply_batch(Uuid::new_v4(), request).unwrap_err().code,
        "PLAN_STALE"
    );
    assert_eq!(ws.record(branch).unwrap(), original);
    let mut request = restore(branch, true, None);
    request["expect_workspace_revision"] =
        ws.preview_batch(request.clone()).unwrap()["workspace_revision"].clone();
    let operation = Uuid::new_v4();
    let result = ws.apply_batch(operation, request.clone()).unwrap();
    assert_eq!(ws.apply_batch(operation, request).unwrap(), result);
    assert!(ws.record(parent).unwrap().deleted_at.is_some());
    assert_eq!(ws.record(branch).unwrap().scope_id, None);
    assert!(ws.record(branch).unwrap().deleted_at.is_none());
    assert_eq!(ws.record(direction).unwrap().scope_id, Some(branch));
    assert_eq!(ws.record(topic).unwrap().scope_id, Some(direction));
    assert!(ws.record(topic).unwrap().deleted_at.is_none());
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn a_recoverable_attachment_folder_can_change_location_within_its_owner() {
    let (_root, ws) = setup();
    let owner = Uuid::new_v4();
    let other = Uuid::new_v4();
    let parent = Uuid::new_v4();
    let child = Uuid::new_v4();
    let foreign = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":owner,"fields":{"role":"direction","title":"资料所属方向"}},
        {"action":"create","kind":"category","id":other,"fields":{"role":"direction","title":"另一方向"}},
        {"action":"create","kind":"attachment_folder","id":parent,"fields":{"title":"旧目录","owner_id":owner,"owner_type":"category"}},
        {"action":"create","kind":"attachment_folder","id":child,"fields":{"title":"待恢复目录","owner_id":owner,"owner_type":"category","parent_folder_id":parent}},
        {"action":"create","kind":"attachment_folder","id":foreign,"fields":{"title":"另一方向的目录","owner_id":other,"owner_type":"category"}}
    ]})).unwrap();
    soft_delete(&ws, parent);
    let recover = |to_root, parent_id| {
        json!({"operations":[
            {"action":"restore","id":child,"expect_revision":ws.record(child).unwrap().revision,
             "parent_id":parent_id,"to_root":to_root,"descendants":true}
        ]})
    };
    assert_eq!(
        ws.preview_batch(recover(false, Some(foreign)))
            .unwrap_err()
            .code,
        "INVALID_PARENT"
    );
    assert_eq!(
        ws.preview_batch(recover(false, None)).unwrap_err().code,
        "INVALID_PARENT"
    );
    let mut request = recover(true, None);
    request["expect_workspace_revision"] =
        ws.preview_batch(request.clone()).unwrap()["workspace_revision"].clone();
    ws.apply_batch(Uuid::new_v4(), request).unwrap();
    let recovered = ws.record(child).unwrap();
    assert_eq!(recovered.scope_id, None);
    assert_eq!(recovered.fields["owner_id"], json!(owner));
    assert!(recovered.deleted_at.is_none());
    assert!(ws.record(parent).unwrap().deleted_at.is_some());
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn trash_purge_requires_confirmation_and_removes_only_the_reviewed_batch() {
    let (_root, ws) = setup();
    let parent = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let unrelated = Uuid::new_v4();
    for (id, role, title, parent_id) in [
        (parent, "branch", "上级", None),
        (direction, "direction", "待清理方向", Some(parent)),
        (unrelated, "branch", "其他分支", None),
    ] {
        ws.apply_batch(Uuid::new_v4(), json!({"operations":[
            {"action":"create","kind":"category","id":id,"fields":{"role":role,"title":title,"parent_id":parent_id}}
        ]})).unwrap();
    }
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"section","fields":{"owner_id":direction,"owner_type":"category","key":"overview","title":"概述"}}
    ]})).unwrap();
    let sections = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items;
    let section = sections.first().unwrap().id;
    let mut history = Uuid::nil();
    for body in ["旧版待永久清理", "新版待永久清理"] {
        let current = ws.record(section).unwrap();
        history = Uuid::new_v4();
        ws.apply_batch(
            history,
            json!({"operations":[
                {"action":"update","id":section,"expect_revision":current.revision,
                 "expect_body_hash":current.body_hash,"body":body}
            ]}),
        )
        .unwrap();
    }
    let body_path = ws
        .root()
        .join(ws.record(section).unwrap().body_path.unwrap());
    let snapshot = ws.root().join(format!("history/{history}/{section}.md"));
    assert!(body_path.is_file() && snapshot.is_file());
    soft_delete(&ws, direction);
    let batch = ws.record(direction).unwrap().delete_batch_id.unwrap();
    let preview = || serde_json::to_value(ws.preview_trash_purge(batch).unwrap()).unwrap();
    let plan = preview();
    assert_eq!(plan["items"].as_array().unwrap().len(), sections.len() + 1);
    let direction_plan = plan["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == json!(direction))
        .unwrap();
    assert_eq!(direction_plan["parent"], "上级");
    assert_eq!(direction_plan["is_root"], true);
    assert!(
        plan["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["id"] != json!(direction))
            .all(|item| item["is_root"] == false)
    );
    assert_eq!(plan["blockers"], json!([]));
    let rev = plan["workspace_revision"].as_i64().unwrap();
    let operation = Uuid::new_v4();
    assert_eq!(
        ws.apply_trash_purge(operation, batch, rev, "")
            .unwrap_err()
            .code,
        "CONFIRMATION_REQUIRED"
    );
    soft_delete(&ws, unrelated);
    assert_eq!(
        ws.apply_trash_purge(operation, batch, rev, "永久清理")
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    assert!(body_path.is_file() && snapshot.is_file());
    let rev = preview()["workspace_revision"].as_i64().unwrap();
    let result = ws
        .apply_trash_purge(operation, batch, rev, "永久清理")
        .unwrap();
    assert_eq!(result["data"]["purged_records"], sections.len() + 1);
    assert_eq!(
        ws.apply_trash_purge(operation, batch, rev, "永久清理")
            .unwrap(),
        result
    );
    assert!(!body_path.exists() && !snapshot.exists());
    assert!(ws.record(unrelated).unwrap().deleted_at.is_some());
    assert_eq!(ws.record(parent).unwrap().title(), "上级");
    assert_eq!(ws.record(direction).unwrap_err().code, "RECORD_NOT_FOUND");
    assert_eq!(ws.preview_undo(batch).unwrap_err().code, "NO_UNDO_RECORDS");
    assert_eq!(
        ws.historical_body(history, section).unwrap_err().code,
        "RECORD_NOT_FOUND"
    );
    assert_eq!(ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"重复创建"}}
    ]})).unwrap_err().code, "DUPLICATE_ID");
    assert!(ws.doctor().unwrap().healthy);
    assert!(dispatch(&ws, "trash purge", json!({})).is_err());
}

#[test]
fn trash_purge_preserves_drafts_and_targets_of_historical_relations() {
    let (_root, ws) = setup();
    let reference = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let create = |kind, id, fields| {
        ws.apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"create","kind":kind,"id":id,"fields":fields}
            ]}),
        )
        .unwrap();
    };
    create(
        "reference",
        reference,
        json!({"title":"共享文献","type":"article"}),
    );
    create(
        "category",
        direction,
        json!({"role":"direction","title":"引用方向","content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}),
    );
    let sections = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items;
    let section = &sections[0];
    ws.save_draft(research_core::Draft {
        id: section.id,
        base_revision: section.revision,
        base_hash: section.body_hash.clone(),
        body: "待处理草稿".into(),
        saved_at: String::new(),
    })
    .unwrap();
    let relation = Uuid::new_v4();
    create(
        "relation",
        relation,
        json!({"relation_type":"reference_link","from_type":"category","from_id":direction,"to_type":"reference","to_id":reference}),
    );
    soft_delete(&ws, relation);
    soft_delete(&ws, reference);
    soft_delete(&ws, direction);
    for (id, reason) in [(reference, "历史仍引用"), (direction, "未处置的草稿")] {
        let batch = ws.record(id).unwrap().delete_batch_id.unwrap();
        let plan = serde_json::to_value(ws.preview_trash_purge(batch).unwrap()).unwrap();
        assert!(plan["blockers"].to_string().contains(reason), "{plan}");
        assert_eq!(
            ws.apply_trash_purge(
                Uuid::new_v4(),
                batch,
                plan["workspace_revision"].as_i64().unwrap(),
                "永久清理"
            )
            .unwrap_err()
            .code,
            "TRASH_DEPENDENCY"
        );
        assert_eq!(ws.record(id).unwrap().delete_batch_id, Some(batch));
    }
    assert_eq!(ws.draft(section.id).unwrap().unwrap().body, "待处理草稿");
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn attachment_removal_reviews_live_markdown_and_keeps_shared_uses_recoverable() {
    use research_core::{AttachmentAdd, Draft};
    use std::fs;

    let (root, ws) = setup();
    let [direction, another, shared] = std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"附件方向甲","content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}},
        {"action":"create","kind":"category","id":another,"fields":{"role":"direction","title":"附件方向乙"}}
    ]})).unwrap();
    let section = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let input = root.path().join("引用记录.txt");
    fs::write(&input, b"record to retain").unwrap();
    ws.add_attachments(
        Uuid::new_v4(),
        AttachmentAdd {
            paths: vec![input],
            owner_id: Some(direction),
            expect_revision: None,
            folder_id: None,
        },
    )
    .unwrap();
    let attachment = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let bytes = ws.verified_attachment_location(attachment.id).unwrap();
    let body = format!(
        "![引用图片][image]\n\n[image]: attachment:{}\n\n[坏引用](attachment:invalid-id)\n\n\x60[代码示例](attachment:{})\x60\n",
        attachment.id, attachment.id
    );
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"relation","id":shared,"fields":{"from_id":another,"from_type":"category",
            "to_id":attachment.id,"to_type":"attachment","relation_type":"attachment_link","display_name_override":"另一处名称"}},
        {"action":"update","id":section.id,"expect_revision":section.revision,"expect_body_hash":section.body_hash,"body":body}
    ]})).unwrap();
    let section = ws.record(section.id).unwrap();
    ws.save_draft(Draft {
        id: section.id,
        body: format!("[草稿附件](ATTACHMENT&#58;{})", attachment.id),
        base_revision: section.revision,
        base_hash: section.body_hash.clone(),
        saved_at: String::new(),
    })
    .unwrap();
    let read = || dispatch(&ws, "attachment references", json!({"id":attachment.id})).unwrap();
    let initial = read();
    let usage = &initial["attachment_usage"];
    let structured = usage["structured"].as_array().unwrap();
    assert_eq!(structured.len(), 3);
    assert!(
        structured
            .iter()
            .any(|row| row["id"] == json!(shared) && row["owner"]["path"] == json!(["附件方向乙"]))
    );
    assert!(
        structured
            .iter()
            .any(|row| row["owner"]["id"] == json!(section.id))
    );
    let markdown = usage["markdown"].as_array().unwrap();
    assert_eq!(markdown.len(), 2);
    assert!(markdown.iter().all(|row| row["lines"] == json!([1])));
    assert!(markdown.iter().any(|row| row["draft"] == true));
    assert_eq!(usage["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(usage["warnings"][0]["line"], 5);

    let request = |preview: &Value| {
        json!({"expect_workspace_revision":preview["workspace_revision"],"operations":[{
            "action":"delete","id":attachment.id,"expect_revision":attachment.revision,"confirmed":true,
            "attachment_usage_token":preview["attachment_usage_token"],
        }]})
    };
    let mut no_token = request(&initial);
    no_token["operations"][0]
        .as_object_mut()
        .unwrap()
        .remove("attachment_usage_token");
    assert_eq!(
        ws.apply_batch(Uuid::new_v4(), no_token).unwrap_err().code,
        "CONFIRMATION_REQUIRED"
    );

    let path = ws.root().join(section.body_path.as_ref().unwrap());
    let external = format!("{body}\n<attachment:{}>\n", attachment.id);
    fs::write(&path, &external).unwrap();
    assert_eq!(
        ws.apply_batch(Uuid::new_v4(), request(&initial))
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    let fresh = read();
    assert_eq!(fresh["workspace_revision"], initial["workspace_revision"]);
    assert_ne!(
        fresh["attachment_usage_token"],
        initial["attachment_usage_token"]
    );
    let shared_before = ws.record(shared).unwrap();
    let operation = Uuid::new_v4();
    let applied = ws.apply_batch(operation, request(&fresh)).unwrap();
    assert_eq!(ws.apply_batch(operation, request(&fresh)).unwrap(), applied);
    assert_eq!(
        ws.record(attachment.id).unwrap().delete_batch_id,
        Some(operation)
    );
    assert_eq!(ws.record(shared).unwrap().revision, shared_before.revision);
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    assert_eq!(fs::read(&bytes).unwrap(), b"record to retain");
    let deleted = ws.record(attachment.id).unwrap();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[
            {"action":"restore","id":attachment.id,"expect_revision":deleted.revision}
        ]}),
    )
    .unwrap();
    assert_eq!(
        ws.verified_attachment_location(attachment.id).unwrap(),
        bytes
    );
    assert_eq!(
        read()["attachment_usage"]["structured"],
        initial["attachment_usage"]["structured"]
    );
}

#[test]
fn attachment_version_updates_shared_references_and_can_restore_verified_old_bytes() {
    use research_core::AttachmentAdd;
    use std::fs;

    let (root, ws) = setup();
    let [first, second, shared] = std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":first,"kind":"category","fields":{"title":"附件方向甲","role":"direction"}},
        {"action":"create","id":second,"kind":"category","fields":{"title":"附件方向乙","role":"direction"}}
    ]})).unwrap();
    let old = root.path().join("初版.txt");
    let new = root.path().join("实验数据.csv");
    fs::write(&old, b"original bytes").unwrap();
    fs::write(&new, b"key,value\nresult,5").unwrap();
    let attach = |path: &std::path::Path, owner| -> Uuid {
        let receipt = ws
            .add_attachments(
                Uuid::new_v4(),
                AttachmentAdd {
                    paths: vec![path.to_path_buf()],
                    owner_id: owner,
                    expect_revision: None,
                    folder_id: None,
                },
            )
            .unwrap();
        serde_json::from_value(receipt["data"]["results"][0]["id"].clone()).unwrap()
    };
    let id = attach(&old, Some(first));
    let other_asset = attach(&old, None);
    let already_available = attach(&new, None);
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"relation","id":shared,"fields":{"from_id":second,"from_type":"category",
            "to_id":id,"to_type":"attachment","relation_type":"attachment_link","display_name_override":"方向乙自己的名称","purpose":"证据"}}
    ]})).unwrap();
    let relation = ws.record(shared).unwrap();
    let original = ws.record(id).unwrap();
    let original_path = ws.verified_attachment_location(id).unwrap();
    let shared_new_path = ws.verified_attachment_location(already_available).unwrap();
    assert_eq!(
        dispatch(
            &ws,
            "attachment version-preview",
            json!({"id":id,"path":old})
        )
        .unwrap_err()
        .code,
        "ATTACHMENT_UNCHANGED"
    );
    let preview = || {
        dispatch(
            &ws,
            "attachment version-preview",
            json!({"id":id,"path":new}),
        )
        .unwrap()
    };
    let first_plan = preview();
    assert_eq!(
        first_plan["attachment_usage"]["structured"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(first_plan["plan"]["incoming"]["name"], "实验数据.csv");
    let operation = Uuid::new_v4();
    let mut apply =
        json!({"operation_id":operation,"path":new,"confirmed":false,"plan":first_plan["plan"]});
    assert_eq!(
        dispatch(&ws, "attachment version-apply", apply.clone())
            .unwrap_err()
            .code,
        "CONFIRMATION_REQUIRED"
    );
    apply["confirmed"] = json!(true);
    fs::write(&new, b"changed after preview").unwrap();
    assert_eq!(
        dispatch(&ws, "attachment version-apply", apply.clone())
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    assert_eq!(ws.record(id).unwrap().revision, original.revision);
    fs::write(&new, b"key,value\nresult,5").unwrap();
    let applied = dispatch(&ws, "attachment version-apply", apply.clone()).unwrap();
    assert_eq!(
        dispatch(&ws, "attachment version-apply", apply).unwrap(),
        applied
    );
    assert_eq!(
        ws.verified_attachment_location(id).unwrap(),
        shared_new_path
    );
    assert_eq!(
        ws.verified_attachment_location(other_asset).unwrap(),
        original_path
    );
    assert_eq!(
        ws.record(id).unwrap().fields["display_name"],
        original.fields["display_name"]
    );
    assert_eq!(ws.record(id).unwrap().fields["extension"], "csv");
    assert_eq!(ws.attachment_export_filename(id).unwrap(), "初版.txt.csv");
    assert_eq!(ws.record(shared).unwrap().fields, relation.fields);
    assert_eq!(ws.record(shared).unwrap().revision, relation.revision);
    let saved = root.path().join("另存.csv");
    ws.export_attachment(id, &saved).unwrap();
    assert_eq!(fs::read(saved).unwrap(), fs::read(&new).unwrap());

    fs::write(&original_path, b"damaged old bytes").unwrap();
    assert_eq!(
        ws.preview_undo(operation).unwrap_err().code,
        "UNDO_CONFLICT"
    );
    fs::write(&original_path, b"original bytes").unwrap();
    let undo = ws.preview_undo(operation).unwrap();
    ws.apply_undo(
        Uuid::new_v4(),
        operation,
        undo["workspace_revision"].as_i64().unwrap(),
        true,
    )
    .unwrap();
    assert_eq!(ws.verified_attachment_location(id).unwrap(), original_path);
    assert_eq!(ws.record(id).unwrap().fields, original.fields);
    assert!(shared_new_path.is_file());
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn asset_reclamation_only_releases_reviewed_orphans_and_keeps_backups_independent() {
    use research_core::AttachmentAdd;
    use std::fs;

    let (root, ws) = setup();
    let add = |path: std::path::PathBuf| -> Uuid {
        let result = ws
            .add_attachments(
                Uuid::new_v4(),
                AttachmentAdd {
                    paths: vec![path],
                    owner_id: None,
                    expect_revision: None,
                    folder_id: None,
                },
            )
            .unwrap();
        serde_json::from_value(result["data"]["results"][0]["id"].clone()).unwrap()
    };
    let retire = |id| {
        soft_delete(&ws, id);
        let batch = ws.record(id).unwrap().delete_batch_id.unwrap();
        ws.apply_trash_purge(
            Uuid::new_v4(),
            batch,
            ws.info().unwrap().workspace_revision,
            "永久清理",
        )
        .unwrap();
    };
    let inputs: [_; 3] = ["独占文件", "待验证文件", "共享文件"].map(|text| {
        let input = root.path().join(format!("{text}.txt"));
        fs::write(&input, text).unwrap();
        input
    });
    let removable = add(inputs[0].clone());
    let changed = add(inputs[1].clone());
    let kept = add(inputs[2].clone());
    let recoverable = add(inputs[2].clone());
    let removable_path = ws.verified_attachment_location(removable).unwrap();
    let changed_path = ws.verified_attachment_location(changed).unwrap();
    let kept_path = ws.verified_attachment_location(kept).unwrap();
    assert_eq!(
        ws.verified_attachment_location(recoverable).unwrap(),
        kept_path
    );
    soft_delete(&ws, recoverable);
    let preview = || dispatch(&ws, "attachment reclaim-preview", json!({})).unwrap();
    assert!(preview()["plan"]["files"].as_array().unwrap().is_empty());
    retire(removable);
    retire(changed);
    let backup = root.path().join("独立备份.zip");
    ws.backup(&backup).unwrap();
    let first = preview();
    let files = first["plan"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(first["retained_assets"], 1);
    let changed_hash = changed_path.file_name().unwrap().to_str().unwrap();
    let removable_hash = removable_path.file_name().unwrap().to_str().unwrap();
    let mut request = json!({"plan":first["plan"],"selected":[changed_hash],"confirmation":"", "operation_id":Uuid::new_v4()});
    assert_eq!(
        dispatch(&ws, "attachment reclaim-apply", request.clone())
            .unwrap_err()
            .code,
        "CONFIRMATION_REQUIRED"
    );
    request["confirmation"] = json!("释放空间");
    fs::write(&changed_path, b"unexpected external bytes").unwrap();
    assert_eq!(
        dispatch(&ws, "attachment reclaim-apply", request.clone())
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    assert_eq!(
        fs::read(&changed_path).unwrap(),
        b"unexpected external bytes"
    );
    assert!(removable_path.is_file());
    let fresh = preview();
    assert_eq!(fresh["issues"][0]["sha256"], changed_hash);
    request["plan"] = fresh["plan"].clone();
    request["selected"] = json!([removable_hash]);
    let released = dispatch(&ws, "attachment reclaim-apply", request.clone()).unwrap();
    assert_eq!(released["data"]["reclaimed_files"], 1);
    assert_eq!(
        released["data"]["reclaimed_bytes"],
        fs::metadata(&inputs[0]).unwrap().len()
    );
    assert_eq!(
        dispatch(&ws, "attachment reclaim-apply", request).unwrap(),
        released
    );
    assert!(!removable_path.exists());
    assert!(kept_path.is_file());
    assert!(ws.record(recoverable).unwrap().deleted_at.is_some());

    let restored = Workspace::restore_backup(&backup, &root.path().join("备份恢复")).unwrap();
    let relative = removable_path.strip_prefix(ws.root()).unwrap();
    assert_eq!(
        fs::read(restored.root().join(relative)).unwrap(),
        fs::read(&inputs[0]).unwrap()
    );
    let again = add(inputs[0].clone());
    assert_eq!(
        ws.verified_attachment_location(again).unwrap(),
        removable_path
    );
    assert_eq!(
        fs::read(&removable_path).unwrap(),
        fs::read(&inputs[0]).unwrap()
    );
}

#[test]
fn trash_purge_retires_an_attachment_record_without_reclaiming_its_blob() {
    let (root, ws) = setup();
    let local = root.path().join("验收资料.txt");
    std::fs::write(&local, "永久清理共用字节测试").unwrap();
    let add = research_core::AttachmentAdd {
        paths: vec![local],
        owner_id: None,
        expect_revision: None,
        folder_id: None,
    };
    let add_operation = Uuid::new_v4();
    ws.add_attachments(add_operation, add.clone()).unwrap();
    let attachment = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let info = ws.attachment_info(attachment.id).unwrap();
    let asset_path = ws.root().join(&info.relative_path);
    let draft_owner = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":draft_owner,"kind":"resource","fields":{"title":"仅草稿引用的资源","type":"dataset"}}
    ]})).unwrap();
    let body = format!(
        "[附件资料][stored]\n\n[stored]: attachment:{}",
        attachment.id
    );
    ws.save_draft(research_core::Draft {
        id: draft_owner,
        body: body.clone(),
        base_revision: 1,
        base_hash: None,
        saved_at: String::new(),
    })
    .unwrap();
    soft_delete(&ws, attachment.id);
    let batch = ws.record(attachment.id).unwrap().delete_batch_id.unwrap();
    let blocked = serde_json::to_value(ws.preview_trash_purge(batch).unwrap()).unwrap();
    assert_eq!(blocked["blockers"][0]["related_id"], json!(draft_owner));
    assert_eq!(blocked["blockers"][0]["reason"], "其他对象的草稿仍有链接");
    assert!(ws.clear_draft(draft_owner, &body).unwrap());
    let plan = serde_json::to_value(ws.preview_trash_purge(batch).unwrap()).unwrap();
    assert_eq!(plan["blockers"], json!([]));
    ws.apply_trash_purge(
        Uuid::new_v4(),
        batch,
        plan["workspace_revision"].as_i64().unwrap(),
        "永久清理",
    )
    .unwrap();
    assert!(ws.record(attachment.id).is_err());
    assert_eq!(
        ws.add_attachments(add_operation, add).unwrap_err().code,
        "OPERATION_PURGED"
    );
    assert_eq!(
        std::fs::read_to_string(asset_path).unwrap(),
        "永久清理共用字节测试"
    );
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn archived_and_recycled_branches_leave_shared_references_and_assets_available() {
    let (temp, ws) = setup();
    let branch = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let other = Uuid::new_v4();
    let paper = Uuid::new_v4();
    let section = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":branch,"kind":"category","fields":{"role":"branch","title":"待归档分类"}},
        {"action":"create","id":direction,"kind":"category","fields":{"role":"direction","title":"待删除方向","parent_id":branch}},
        {"action":"create","id":other,"kind":"category","fields":{"role":"direction","title":"仍在使用的方向"}},
        {"action":"create","id":section,"kind":"section","fields":{"owner_id":direction,"owner_type":"category","key":"reference_scope","title":"来源板块"}},
        {"action":"create","id":paper,"kind":"reference","fields":{"type":"article","title":"多人共用的合成文献"}},
        {"action":"create","kind":"relation","fields":{"from_id":direction,"from_type":"category","to_id":paper,"to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":section,"from_type":"section","to_id":paper,"to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":other,"from_type":"category","to_id":paper,"to_type":"reference","relation_type":"reference_link"}}
    ]})).unwrap();
    let file = temp.path().join("共享.txt");
    std::fs::write(&file, "共享字节").unwrap();
    for owner in [direction, other] {
        ws.add_attachments(
            Uuid::new_v4(),
            research_core::AttachmentAdd {
                paths: vec![file.clone()],
                owner_id: Some(owner),
                expect_revision: None,
                folder_id: None,
            },
        )
        .unwrap();
    }
    let attachment = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert!(!attachment.is_empty());
    let archive = |state| {
        ws.apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{"action":"archive","id":branch,
        "expect_revision":ws.record(branch).unwrap().revision,"archived":state}]}),
        )
        .unwrap()
    };
    let scoped_papers = |owner_id, include_archived| {
        dispatch(
            &ws,
            "reference catalogue",
            json!({"owner_id":owner_id,"include_archived":include_archived}),
        )
        .unwrap()["items"]
            .clone()
    };
    assert_eq!(scoped_papers(section, false)[0]["id"], json!(paper));
    archive(true);
    for owner in [direction, section] {
        assert_eq!(scoped_papers(owner, false), json!([]));
        assert_eq!(scoped_papers(owner, true)[0]["id"], json!(paper));
    }
    assert_eq!(scoped_papers(other, false)[0]["id"], json!(paper));
    assert!(
        !ws.tree(Default::default())
            .unwrap()
            .iter()
            .any(|row| row.record.id == branch)
    );
    assert!(
        ws.tree(research_core::TreeQuery {
            include_archived: true,
            ..Default::default()
        })
        .unwrap()
        .iter()
        .any(|row| row.record.id == direction)
    );
    archive(false);
    assert_eq!(scoped_papers(section, false)[0]["id"], json!(paper));
    soft_delete(&ws, branch);
    let deleted = ws.record(branch).unwrap();
    assert!(ws.record(direction).unwrap().deleted_at.is_some());
    assert!(ws.record(other).unwrap().deleted_at.is_none());
    assert!(ws.record(paper).unwrap().deleted_at.is_none());
    for item in attachment {
        assert_eq!(
            ws.attachment_info(item.id).unwrap().availability,
            "available"
        );
    }
    let batch = deleted.delete_batch_id.unwrap();
    let preview = ws.preview_undo(batch).unwrap();
    ws.apply_undo(
        Uuid::new_v4(),
        batch,
        preview["workspace_revision"].as_i64().unwrap(),
        true,
    )
    .unwrap();
    assert!(ws.record(branch).unwrap().deleted_at.is_none());
    assert_eq!(ws.record(direction).unwrap().scope_id, Some(branch));
    assert!(ws.record(direction).unwrap().deleted_at.is_none());
    soft_delete(&ws, branch);
    let alternative = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","fields":{"role":"branch","title":"待归档分类"}},
        {"action":"create","kind":"category","id":alternative,"fields":{"role":"branch","title":"新的恢复位置"}}
    ]})).unwrap();
    let deleted = ws.record(branch).unwrap();
    let recover = |parent| {
        json!({"operations":[{"action":"restore","id":branch,"expect_revision":deleted.revision,
        "descendants":true,"parent_id":parent}]})
    };
    assert_eq!(
        ws.apply_batch(Uuid::new_v4(), recover(None))
            .unwrap_err()
            .code,
        "DUPLICATE_RECORD"
    );
    assert_eq!(
        ws.apply_batch(Uuid::new_v4(), recover(Some(other)))
            .unwrap_err()
            .code,
        "INVALID_PARENT"
    );
    assert_eq!(ws.record(branch).unwrap(), deleted);
    assert!(ws.record(direction).unwrap().deleted_at.is_some());
    ws.apply_batch(Uuid::new_v4(), recover(Some(alternative)))
        .unwrap();
    assert_eq!(ws.record(branch).unwrap().scope_id, Some(alternative));
    assert_eq!(ws.record(direction).unwrap().scope_id, Some(branch));
    assert!(ws.record(direction).unwrap().deleted_at.is_none());
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn research_graph_filters_shared_resources_and_refreshes_after_unlink() {
    let (_root, ws) = setup();
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let topic = Uuid::new_v4();
    let paper = Uuid::new_v4();
    let resource = Uuid::new_v4();
    let software = Uuid::new_v4();
    let material_link = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":first,"kind":"category","fields":{"title":"采集方法","role":"direction"}},
        {"action":"create","id":second,"kind":"category","fields":{"title":"测量方法","role":"direction"}},
        {"action":"create","id":topic,"kind":"topic","fields":{"title":"具体实验","direction_id":first}},
        {"action":"create","id":paper,"kind":"reference","fields":{"title":"合成实验文献","type":"article"}},
        {"action":"create","id":software,"kind":"resource","fields":{"title":"仪器校验工具","type":"software","url":"https://example.test/software"}},
        {"action":"create","id":resource,"kind":"resource","fields":{"title":"合成测量数据","type":"dataset","url":"https://example.test/data"}},
        {"action":"create","id":material_link,"kind":"relation","fields":{"from_id":first,"from_type":"category","to_id":resource,
            "to_type":"resource","relation_type":"resource_link","note":"实验输入"}},
        {"action":"create","kind":"relation","fields":{"from_id":topic,"from_type":"topic","to_id":resource,"to_type":"resource","relation_type":"resource_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":topic,"from_type":"topic","to_id":second,"to_type":"category","relation_type":"secondary_direction"}},
        {"action":"create","kind":"relation","fields":{"from_id":second,"from_type":"category","to_id":paper,"to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":second,"from_type":"category","to_id":software,"to_type":"resource","relation_type":"resource_link"}}
    ]})).unwrap();
    let graph = |hops, limit, relation_types| {
        dispatch(
            &ws,
            "relation graph",
            json!({
                "root":topic,"hops":hops,"limit":limit,"relation_types":relation_types
            }),
        )
        .unwrap()
    };
    let has_node = |graph: &Value, id| {
        graph["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["record"]["id"] == json!(id))
    };
    let local = graph(1, 10, json!([]));
    assert!(has_node(&local, resource) && has_node(&local, second));
    assert!(!has_node(&local, paper) && !has_node(&local, software));
    let expanded = graph(2, 10, json!([]));
    assert!(
        has_node(&expanded, first) && has_node(&expanded, paper) && has_node(&expanded, software)
    );
    let filtered = graph(3, 10, json!(["resource_link"]));
    assert!(has_node(&filtered, resource) && has_node(&filtered, first));
    assert!(!has_node(&filtered, second) && !has_node(&filtered, paper));
    let limited = graph(3, 1, json!([]));
    assert_eq!(limited["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(limited["hidden"], 2);
    let found = ws
        .search(research_core::SearchQuery {
            query: "合成测量".into(),
            kind: Some(Kind::Resource),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(found.items[0].record.id, resource);
    assert_eq!(
        found.items[0].record.fields["url"],
        "https://example.test/data"
    );
    soft_delete(&ws, material_link);
    let refreshed = graph(3, 10, json!(["resource_link"]));
    assert!(has_node(&refreshed, resource) && !has_node(&refreshed, first));
    assert_eq!(refreshed["edges"].as_array().unwrap().len(), 1);
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn scoring_accounts_for_negative_dimensions_and_refuses_mixed_template_ranking() {
    let (_root, ws) = setup();
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let template = Uuid::new_v4();
    let full = Uuid::new_v4();
    let partial = Uuid::new_v4();
    let snapshot = |version| {
        json!({"title":"合成权重模板","version":version,"template_id":template,"dimensions":[
            {"key":"benefit","title":"收益","min":0,"max":10,"weight":1,"direction":"higher_better","anchors":{}},
            {"key":"difficulty","title":"难度","min":0,"max":10,"weight":1,"direction":"lower_better","anchors":{}}
        ]})
    };
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":first,"kind":"category","fields":{"role":"direction","title":"完整评价"}},
        {"action":"create","id":second,"kind":"category","fields":{"role":"direction","title":"部分评价"}},
        {"action":"create","id":full,"kind":"evaluation","fields":{"owner_id":first,"owner_type":"category","owner_role_at_evaluation":"direction",
            "template_snapshot":snapshot(1),"scores":[{"dimension_key":"benefit","value":8},{"dimension_key":"difficulty","value":8}]}},
        {"action":"create","id":partial,"kind":"evaluation","fields":{"owner_id":second,"owner_type":"category","owner_role_at_evaluation":"direction",
            "template_snapshot":snapshot(2),"scores":[{"dimension_key":"benefit","value":8},{"dimension_key":"difficulty","value":null}]}}
    ]})).unwrap();
    assert_eq!(ws.evaluation_score(full).unwrap().score, Some(5.0));
    let partial_score = ws.evaluation_score(partial).unwrap();
    assert_eq!(partial_score.score, None);
    assert_eq!(partial_score.partial_score, Some(8.0));
    assert_eq!(partial_score.coverage, 0.5);
    assert_eq!(ws.evaluation_overview("direction").unwrap(), json!([]));
    for (owner, evaluation) in [(first, full), (second, partial)] {
        ws.select_evaluation(
            Uuid::new_v4(),
            owner,
            ws.record(owner).unwrap().revision,
            Some(evaluation),
        )
        .unwrap();
    }
    let overview = ws.evaluation_overview("direction").unwrap();
    assert_eq!(overview.as_array().unwrap().len(), 2);
    assert_ne!(overview[0]["template_key"], overview[1]["template_key"]);
    let complete = overview
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(first))
        .unwrap();
    let incomplete = overview
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(second))
        .unwrap();
    assert_eq!(complete["summary"]["score"], 5.0);
    assert_eq!(incomplete["summary"]["score"], Value::Null);
    assert_eq!(incomplete["summary"]["coverage"], 0.5);
    assert_eq!(
        ws.compare_evaluations(&[first, second]).unwrap()["comparable"],
        false
    );
    let topic = Uuid::new_v4();
    let topic_score = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"topic","id":topic,"fields":{"title":"高分选题","direction_id":first}},
        {"action":"create","kind":"evaluation","id":topic_score,"fields":{"owner_id":topic,"owner_type":"topic",
            "template_snapshot":snapshot(1),"scores":[{"dimension_key":"benefit","value":9},{"dimension_key":"difficulty","value":1}]}}
    ]})).unwrap();
    assert_eq!(ws.evaluation_overview("topic").unwrap(), json!([]));
    ws.select_evaluation(
        Uuid::new_v4(),
        topic,
        ws.record(topic).unwrap().revision,
        Some(topic_score),
    )
    .unwrap();
    assert_eq!(ws.evaluation_score(topic_score).unwrap().score, Some(9.0));
    assert_eq!(
        ws.record(first).unwrap().fields["current_evaluation_id"],
        json!(full)
    );
    assert_eq!(ws.evaluation_score(full).unwrap().score, Some(5.0));
    assert_eq!(
        ws.evaluation_overview("direction")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        ws.evaluation_overview("topic")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    ws.select_evaluation(
        Uuid::new_v4(),
        second,
        ws.record(second).unwrap().revision,
        None,
    )
    .unwrap();
    assert_eq!(
        ws.evaluation_overview("direction").unwrap(),
        json!([complete])
    );
}

#[test]
fn comparison_and_reading_exports_keep_selected_scores_context_and_evidence() {
    use research_core::{ExportFormat, ExportRequest, ExportScope};
    use std::fs;

    let (temp, workspace) = setup();
    let parent = Uuid::new_v4();
    let reference = Uuid::new_v4();
    let selected = [Uuid::new_v4(), Uuid::new_v4()];
    let omitted = Uuid::new_v4();
    let template = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":parent,"fields":{"role":"branch","title":"比较所属分类"}},
        {"action":"create","kind":"reference","id":reference,"fields":{"type":"article","title":"中文评估证据"}},
        {"action":"create","kind":"category","id":omitted,"fields":{"role":"direction","title":"未选择的方向"}}
    ]})).unwrap();
    for (id, title, value) in [(selected[0], "甲方案", 4), (selected[1], "乙方案", 8)] {
        let evaluation = Uuid::new_v4();
        workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
            {"action":"create","kind":"category","id":id,"fields":{"role":"direction","title":title,"parent_id":parent,"content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}},
            {"action":"create","kind":"evaluation","id":evaluation,"fields":{"owner_id":id,"owner_type":"category",
                "owner_role_at_evaluation":"direction","verification_status":"verified","conclusion":"两阶段验证",
                "template_snapshot":{"title":"比较模板","version":1,"template_id":template,"dimensions":[
                    {"key":"quality","title":"质量","min":0,"max":10,"weight":1,"direction":"higher_better","anchors":{}}
                ]},"scores":[{"dimension_key":"quality","value":value,"reason":"使用 \"基准\", 中文理由","evidence_reference_ids":[reference]}]}}
        ]})).unwrap();
        workspace
            .select_evaluation(
                Uuid::new_v4(),
                id,
                workspace.record(id).unwrap().revision,
                Some(evaluation),
            )
            .unwrap();
    }
    let section = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(selected[0]),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|record| record.fields["key"] == "requirements")
        .unwrap();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"update","id":section.id,
        "expect_revision":section.revision,"expect_body_hash":section.body_hash,"body":"需要独立实验数据"}]})).unwrap();
    let result = workspace.compare_evaluations(&selected).unwrap();
    assert_eq!(result["comparable"], true);
    assert_eq!(
        result["items"][0]["path"],
        json!(["比较所属分类", "甲方案"])
    );
    assert_eq!(
        result["items"][0]["sections"][0]["excerpt"],
        "需要独立实验数据"
    );
    assert_eq!(
        result["items"][0]["evidence_references"][reference.to_string()],
        "中文评估证据"
    );
    assert_eq!(result["items"][1]["summary"]["score"], 8.0);
    assert!(
        workspace
            .evaluation_overview("direction")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["verification_status"] == "verified")
    );
    let visible = dispatch(
        &workspace,
        "evaluation overview",
        json!({"role":"direction","owner_ids":[selected[1],selected[1],omitted,parent]}),
    )
    .unwrap();
    assert_eq!(visible.as_array().unwrap().len(), 1);
    assert_eq!(visible[0]["id"], json!(selected[1]));
    assert_eq!(visible[0]["summary"]["score"], 8.0);
    assert_eq!(
        dispatch(
            &workspace,
            "evaluation overview",
            json!({"role":"direction","owner_ids":[]}),
        )
        .unwrap(),
        json!([])
    );
    for (format, name) in [
        (ExportFormat::Markdown, "比较.md"),
        (ExportFormat::Csv, "比较.csv"),
    ] {
        let path = temp.path().join(name);
        workspace
            .export_data(ExportRequest {
                path: path.clone(),
                format,
                limits: Default::default(),
                scope: ExportScope {
                    roots: vec![selected[1], selected[0], selected[1]],
                    evaluation_details: true,
                    evaluation_list: true,
                    ..Default::default()
                },
            })
            .unwrap();
        let body = fs::read_to_string(path).unwrap();
        assert!(
            body.contains("甲方案") && body.contains("乙方案") && !body.contains("未选择的方向")
        );
        assert!(
            body.contains("质量 · 8 · 使用")
                && body.contains("依据 中文评估证据")
                && body.contains("两阶段验证")
        );
        if name.ends_with(".csv") {
            assert!(body.contains("评分维度与依据\r\n"));
            assert!(body.contains("\"\"基准\"\", 中文理由"));
            let rows: Vec<_> = body.lines().collect();
            assert_eq!(rows.len(), 3);
            assert!(rows[1].contains("比较所属分类 / 乙方案"));
            assert!(rows[2].contains("比较所属分类 / 甲方案"));
        } else {
            let headings: Vec<_> = body
                .lines()
                .filter(|line| line.starts_with("## "))
                .collect();
            assert_eq!(
                headings,
                ["## 比较所属分类 / 乙方案", "## 比较所属分类 / 甲方案"]
            );
        }
    }
    for (format, name) in [
        (ExportFormat::Csv, "仅评分清单.csv"),
        (ExportFormat::Json, "仅评分清单.json"),
    ] {
        let path = temp.path().join(name);
        let request = ExportRequest {
            path: path.clone(),
            format,
            limits: Default::default(),
            scope: ExportScope {
                roots: selected.to_vec(),
                sections: false,
                evaluation_details: false,
                ..Default::default()
            },
        };
        workspace.export_data(request.clone()).unwrap();
        let text = fs::read_to_string(path).unwrap();
        for excluded in ["中文理由", "两阶段验证", "中文评估证据"] {
            assert!(!text.contains(excluded));
        }
        assert!(text.contains("比较模板"));
        if format == ExportFormat::Json {
            let json: Value = serde_json::from_str(&text).unwrap();
            let fields = &json["records"]
                .as_array()
                .unwrap()
                .iter()
                .find(|record| record["kind"] == "evaluation")
                .unwrap()["fields"];
            assert!(fields["scores"][0]["value"].is_number());
            assert!(fields["scores"][0].get("reason").is_none());
            assert!(fields["scores"][0].get("evidence_refs").is_none());

            let details_path = temp.path().join("评分详情.json");
            workspace
                .export_data(ExportRequest {
                    path: details_path.clone(),
                    scope: ExportScope {
                        evaluation_details: true,
                        ..request.scope
                    },
                    ..request
                })
                .unwrap();
            let text = fs::read_to_string(details_path).unwrap();
            assert!(
                text.contains("中文理由")
                    && text.contains("两阶段验证")
                    && text.contains("中文评估证据")
            );
        } else {
            assert!(text.contains("4.00") && text.contains("8.00"));
        }
    }
}

#[test]
fn confirmed_history_undo_restores_old_body_and_rejects_later_revisions() {
    let (_root, ws) = setup();
    let direction = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":direction,"kind":"category","fields":{"title":"调研","role":"direction","content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}}
    ]})).unwrap();
    let section = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .next()
        .unwrap();
    fn edit(ws: &Workspace, id: Uuid, body: &str) -> Uuid {
        let current = ws.record(id).unwrap();
        let op = Uuid::new_v4();
        ws.apply_batch(op,json!({"operations":[
            {"action":"update","id":id,"expect_revision":current.revision,"expect_body_hash":current.body_hash,"body":body}
        ]})).unwrap();
        op
    }
    let original = edit(&ws, section.id, "旧版");
    let recent = edit(&ws, section.id, "新版");
    assert_eq!(ws.preview_undo(original).unwrap_err().code, "UNDO_CONFLICT");
    assert_eq!(
        ws.historical_body(recent, section.id).unwrap()["body"],
        "旧版"
    );
    let preview = ws.preview_undo(recent).unwrap();
    ws.apply_undo(
        Uuid::new_v4(),
        recent,
        preview["workspace_revision"].as_i64().unwrap(),
        true,
    )
    .unwrap();
    assert_eq!(
        ws.markdown(section.id).unwrap().body.as_deref(),
        Some("旧版")
    );
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn undo_checks_disk_changes_even_when_the_original_batch_only_changed_metadata() {
    let (_root, ws) = setup();
    let resource = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"resource","id":resource,"fields":{"title":"原题名","type":"dataset"},"body":"应用内保存的正文"}
    ]})).unwrap();
    let original = ws.record(resource).unwrap();
    let renamed = Uuid::new_v4();
    ws.apply_batch(renamed,json!({"operations":[
        {"action":"update","id":resource,"expect_revision":original.revision,"fields":{"title":"修改后的题名"}}
    ]})).unwrap();
    let preview = ws.preview_undo(renamed).unwrap();
    let revision = preview["workspace_revision"].as_i64().unwrap();
    let path = ws.root().join(original.body_path.unwrap());
    std::fs::write(&path, "未登记的外部修改").unwrap();

    assert_eq!(ws.preview_undo(renamed).unwrap_err().code, "BODY_CONFLICT");
    let result = ws.apply_undo(Uuid::new_v4(), renamed, revision, true);
    assert_eq!(result.unwrap_err().code, "BODY_CONFLICT");
    assert_eq!(ws.info().unwrap().workspace_revision, revision);
    assert_eq!(ws.record(resource).unwrap().title(), "修改后的题名");
    assert_eq!(std::fs::read_to_string(path).unwrap(), "未登记的外部修改");
}

#[test]
fn undo_cannot_hide_objects_still_used_by_an_open_research_task() {
    let (_root, ws) = setup();
    let direction = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":direction,"fields":{"title":"无线调研","role":"direction"}}
    ]})).unwrap();
    let resource = Uuid::new_v4();
    let created = Uuid::new_v4();
    ws.apply_batch(created,json!({"operations":[
        {"action":"create","kind":"resource","id":resource,"fields":{"title":"任务使用的资料","type":"dataset"}}
    ]})).unwrap();
    let original = ws.record(resource).unwrap();
    let task = ws
        .register_task(
            Uuid::new_v4(),
            serde_json::from_value(json!({
                "target_id":direction,"create_topics":true,"read_only_refs":[resource]
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(ws.record(resource).unwrap().revision, original.revision);

    let revision = ws.info().unwrap().workspace_revision;
    let error = ws.preview_undo(created).unwrap_err();
    assert_eq!(error.code, "UNDO_CONFLICT");
    assert_eq!(error.details["task_id"], json!(task.payload.task_id));
    assert_eq!(error.details["record_id"], json!(resource));
    let applied = ws.apply_undo(Uuid::new_v4(), created, revision, true);
    assert_eq!(applied.unwrap_err().code, "UNDO_CONFLICT");
    assert!(ws.record(resource).unwrap().deleted_at.is_none());
    assert_eq!(ws.info().unwrap().workspace_revision, revision);

    ws.close_task(task.payload.task_id, false).unwrap();
    let preview = ws.preview_undo(created).unwrap();
    ws.apply_undo(
        Uuid::new_v4(),
        created,
        preview["workspace_revision"].as_i64().unwrap(),
        true,
    )
    .unwrap();
    assert!(ws.record(resource).unwrap().deleted_at.is_some());
    assert_eq!(
        ws.research_task(task.payload.task_id).unwrap().status,
        "closed"
    );
}

#[test]
fn restoring_one_historical_body_uses_the_confirmed_hash_and_preserves_newer_metadata() {
    let (_root, ws) = setup();
    let resource = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"resource","id":resource,"fields":{"title":"资料","type":"dataset"},"body":"历史正文"}
    ]})).unwrap();
    let relative = ws.record(resource).unwrap().body_path.unwrap();
    let path = ws.root().join(relative);
    let historical_text = "\u{feff}历史正文\r\n";
    std::fs::write(&path, historical_text).unwrap();
    let historical_hash = ws
        .register_external_markdown(resource)
        .unwrap()
        .record
        .body_hash;
    let edit = |fields: Value, body: Option<&str>| {
        let current = ws.record(resource).unwrap();
        let operation = Uuid::new_v4();
        ws.apply_batch(operation,json!({"operations":[
            {"action":"update","id":resource,"expect_revision":current.revision,"expect_body_hash":current.body_hash,"fields":fields,"body":body}
        ]})).unwrap();
        operation
    };
    let history = edit(json!({}), Some("窗口打开时的正文"));
    let by_hash = |record_id, hash| {
        dispatch(
            &ws,
            "history body-by-hash",
            json!({"record_id":record_id,"body_hash":hash}),
        )
    };
    assert_eq!(
        by_hash(resource, historical_hash.as_deref().unwrap()).unwrap(),
        historical_text
    );
    assert_eq!(
        by_hash(Uuid::new_v4(), historical_hash.as_deref().unwrap()).unwrap(),
        Value::Null
    );
    assert_eq!(
        by_hash(resource, "bad-hash").unwrap_err().code,
        "INVALID_INPUT"
    );
    let restore = |baseline: Option<String>| {
        dispatch(
            &ws,
            "history restore-body",
            json!({
                "batch_id":history,"record_id":resource,"expect_body_hash":baseline
            }),
        )
    };
    let original_hash = ws.record(resource).unwrap().body_hash;
    edit(json!({}), Some("并发写入"));
    assert_eq!(
        by_hash(resource, historical_hash.as_deref().unwrap()).unwrap(),
        historical_text
    );
    assert_eq!(restore(original_hash).unwrap_err().code, "BODY_CONFLICT");
    let confirmed_hash = ws.record(resource).unwrap().body_hash;
    edit(json!({}), Some("确认后再次写入"));
    assert_eq!(restore(confirmed_hash).unwrap_err().code, "BODY_CONFLICT");
    assert_eq!(
        ws.markdown(resource).unwrap().body.as_deref(),
        Some("确认后再次写入")
    );
    let current_hash = ws.record(resource).unwrap().body_hash;
    edit(json!({"title":"更新后的资料"}), None);
    let restored = restore(current_hash.clone()).unwrap();
    assert_eq!(restored["changed"], true);
    let current = ws.markdown(resource).unwrap();
    assert_eq!(current.record.title(), "更新后的资料");
    assert_eq!(current.body.as_deref(), Some("历史正文\r\n"));
    assert_eq!(current.record.body_hash, historical_hash);
    assert_eq!(std::fs::read(path).unwrap(), historical_text.as_bytes());
    assert_eq!(restore(current_hash).unwrap()["changed"], false);
    assert_eq!(
        ws.record(resource).unwrap().revision,
        current.record.revision
    );
}

#[test]
fn builtin_prompt_renders_context_only_when_requested_and_does_not_create_a_task() {
    let (_root, ws) = setup();
    let prompt = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Prompt),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.title() == "具体选题挖掘")
        .unwrap();
    assert_eq!(
        dispatch(&ws, "prompt render", json!({"id":prompt.id}))
            .unwrap_err()
            .code,
        "PROMPT_VARIABLE_REQUIRED"
    );
    ws.save_research_constraints(
        Uuid::new_v4(),
        serde_json::from_value(json!({"equipment":"本地低功耗设备"})).unwrap(),
    )
    .unwrap();
    let payload = |include| json!({"id":prompt.id,"values":{"target_title":"主题 {{example}}"},"include_constraints":include});
    let private = dispatch(&ws, "prompt render", payload(false)).unwrap();
    assert!(!private["text"].as_str().unwrap().contains("低功耗设备"));
    let provided = dispatch(&ws, "prompt render", payload(true)).unwrap();
    assert!(provided["text"].as_str().unwrap().contains("低功耗设备"));
    assert!(
        provided["text"]
            .as_str()
            .unwrap()
            .contains("主题 {{example}}")
    );
    assert!(ws.research_tasks().unwrap().is_empty());
}

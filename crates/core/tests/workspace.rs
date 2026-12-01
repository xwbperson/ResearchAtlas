use research_core::Workspace;
use serde_json::json;
use uuid::Uuid;
mod common;

#[test]
fn tree_snapshot_skips_unrelated_changes_and_detects_owner_revisions_and_archive_scope() {
    use research_core::{Kind, RecordQuery, dispatch};

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("workspace"), "分类树刷新").unwrap();
    let [direction, topic] = std::array::from_fn(|_| Uuid::new_v4());
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","id":direction,"kind":"category","fields":{"title":"方向","role":"direction"}},
        {"action":"create","id":topic,"kind":"topic","fields":{"title":"选题","direction_id":direction}}
    ]})).unwrap();

    let snapshot = |known: Option<&serde_json::Value>, include_archived| {
        dispatch(
            &workspace,
            "category tree-snapshot",
            json!({
                "known_stamp":known,"include_archived":include_archived
            }),
        )
        .unwrap()
    };
    let initial = snapshot(None, false);
    assert_eq!(initial["items"].as_array().unwrap().len(), 2);
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"reference","fields":{"title":"独立文献","type":"article"}}
    ]})).unwrap();
    let unchanged = snapshot(Some(&initial["stamp"]), false);
    assert_eq!(unchanged["stamp"], initial["stamp"]);
    assert!(unchanged["items"].is_null());

    let section = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let before = workspace.record(topic).unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"update","id":section.id,"expect_revision":section.revision,
                 "expect_body_hash":section.body_hash,"body":"新的调研正文"}
            ]}),
        )
        .unwrap();
    let edited = snapshot(Some(&initial["stamp"]), false);
    assert_ne!(edited["stamp"], initial["stamp"]);
    let after = workspace.record(topic).unwrap();
    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(edited["items"][1]["record"]["revision"], after.revision);

    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"archive","id":topic,"expect_revision":after.revision,"archived":true}
            ]}),
        )
        .unwrap();
    let visible = snapshot(Some(&edited["stamp"]), false);
    assert_eq!(visible["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        snapshot(Some(&visible["stamp"]), true)["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn batch_reference_status_change_checks_all_revisions_and_preserves_other_fields() {
    use research_core::dispatch;

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("workspace"), "文献整理").unwrap();
    let [first, second] = std::array::from_fn(|_| Uuid::new_v4());
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"reference","id":first,"fields":{
            "title":"第一篇","type":"article","verification_status":"verified","source_note":"已核对出版页"
        }},
        {"action":"create","kind":"reference","id":second,"fields":{
            "title":"第二篇","type":"article","verification_status":"unverified"
        }}
    ]})).unwrap();
    let before = workspace.record(first).unwrap();
    let outdated = workspace.record(second).unwrap().revision;
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":second,"expect_revision":outdated,"fields":{"source_note":"同事补充的来源"}}
    ]})).unwrap();

    let update_reading = |second_revision| {
        dispatch(
            &workspace,
            "batch apply",
            json!({
                "operation_id":Uuid::new_v4(),"operations":[
                    {"action":"update","id":first,"expect_revision":before.revision,"fields":{"reading_status":"read"}},
                    {"action":"update","id":second,"expect_revision":second_revision,"fields":{"reading_status":"read"}}
                ]
            }),
        )
    };
    assert_eq!(
        update_reading(outdated).unwrap_err().code,
        "REVISION_CONFLICT"
    );
    assert_eq!(workspace.record(first).unwrap(), before);
    let result = update_reading(workspace.record(second).unwrap().revision).unwrap();
    assert_eq!(result["data"]["results"].as_array().unwrap().len(), 2);
    let first = workspace.record(first).unwrap();
    let second = workspace.record(second).unwrap();
    assert_eq!(first.fields["reading_status"], "read");
    assert_eq!(second.fields["reading_status"], "read");
    assert_eq!(first.fields["verification_status"], "verified");
    assert_eq!(second.fields["verification_status"], "unverified");
    assert_eq!(first.fields["source_note"], "已核对出版页");
    assert_eq!(second.fields["source_note"], "同事补充的来源");
}

#[test]
fn sample_workspace_is_usable_and_cannot_replace_an_existing_workspace() {
    let temporary = tempfile::tempdir().unwrap();
    let original_path = temporary.path().join("原工作区");
    let original = Workspace::create(&original_path, "原工作区").unwrap();
    let original_info = original.info().unwrap();
    let sample_path = temporary.path().join("示例工作区");

    let sample = Workspace::create_sample(&sample_path, "示例工作区").unwrap();
    let info = Workspace::open(&sample_path).unwrap().info().unwrap();
    assert_ne!(info.workspace_id, original_info.workspace_id);
    assert_eq!(info.name, "示例工作区");
    assert_eq!((info.topic_count, info.reference_count), (1, 1));
    let direction = sample
        .tree(Default::default())
        .unwrap()
        .into_iter()
        .find(|entry| entry.record.fields["role"] == "direction")
        .unwrap()
        .record;
    let current = direction.fields["current_evaluation_id"].as_str().unwrap();
    let score = sample
        .evaluation_score(Uuid::parse_str(current).unwrap())
        .unwrap();
    assert_eq!(score.score, Some(6.0));
    assert!(sample.doctor().unwrap().healthy);

    assert_eq!(
        Workspace::create_sample(&original_path, "替换")
            .unwrap_err()
            .code,
        "WORKSPACE_ALREADY_EXISTS"
    );
    assert_eq!(
        Workspace::create_sample(&original_path.join("内嵌示例"), "内嵌示例")
            .unwrap_err()
            .code,
        "INVALID_OUTPUT_PATH"
    );
    assert_eq!(original.info().unwrap(), original_info);
}

#[test]
fn similar_topics_report_paths_and_archived_candidates_without_merging() {
    use research_core::dispatch;

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("科研"), "选题提示").unwrap();
    let [
        first_direction,
        second_direction,
        first_topic,
        same_topic,
        similar_topic,
    ] = std::array::from_fn(|_| Uuid::new_v4());
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","id":first_direction,"kind":"category","fields":{"title":"方向一","role":"direction"}},
        {"action":"create","id":second_direction,"kind":"category","fields":{"title":"方向二","role":"direction"}},
        {"action":"create","id":first_topic,"kind":"topic","fields":{"title":"跨域无线性能评估","direction_id":first_direction}},
        {"action":"create","id":same_topic,"kind":"topic","fields":{"title":"跨域无线性能评估","direction_id":second_direction}},
        {"action":"create","id":similar_topic,"kind":"topic","fields":{"title":"跨域无线性能评估方法","direction_id":second_direction}}
    ]})).unwrap();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"archive","id":second_direction,"expect_revision":workspace.record(second_direction).unwrap().revision,"archived":true}
    ]})).unwrap();
    let revision = workspace.info().unwrap().workspace_revision;
    let found = dispatch(
        &workspace,
        "topic similar",
        json!({"title":"跨域无线性能评估","limit":10}),
    )
    .unwrap();
    assert_eq!(found["total"], 3);
    assert_eq!(found["workspace_revision"], revision);
    let items = found["items"].as_array().unwrap();
    assert_eq!(items[0]["match"], "exact");
    assert_eq!(items[1]["match"], "exact");
    let other = items
        .iter()
        .find(|row| row["record"]["id"] == json!(similar_topic))
        .unwrap();
    assert_eq!(other["match"], "similar");
    assert_eq!(other["archived"], true);
    assert_eq!(other["path"], json!(["方向二", "跨域无线性能评估方法"]));
    let limited = dispatch(
        &workspace,
        "topic similar",
        json!({"title":"跨域无线性能评估","exclude_id":first_topic,"limit":1}),
    )
    .unwrap();
    assert_eq!(limited["total"], 2);
    assert_eq!(limited["items"].as_array().unwrap().len(), 1);
    assert_eq!(limited["items"][0]["record"]["id"], json!(same_topic));
    assert_eq!(workspace.info().unwrap().workspace_revision, revision);
    assert_eq!(
        dispatch(&workspace, "topic similar", json!({"title":"  "}))
            .unwrap_err()
            .code,
        "INVALID_INPUT"
    );
}

#[test]
fn specification_updates_preserve_custom_files_and_full_backup_restores_them() {
    use std::fs;

    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("科研工作区");
    let workspace = Workspace::create(&root, "规范更新").unwrap();
    let original_agents = "# 现有用户说明\n保留我的研究习惯。\n".as_bytes();
    let original_cli = "自定义接口说明\n".as_bytes();
    let local = "# 我的工作区专用要求\n".as_bytes();
    fs::write(root.join("AGENTS.md"), original_agents).unwrap();
    fs::write(root.join("specifications/CLI.md"), original_cli).unwrap();
    fs::write(root.join("AGENTS.local.md"), local).unwrap();

    let status = workspace.specifications_status().unwrap();
    for path in ["AGENTS.md", "specifications/CLI.md"] {
        assert!(
            status["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["path"] == path && row["status"] == "modified")
        );
    }
    let result = workspace.refresh_specifications(Uuid::new_v4()).unwrap();
    let preserved = result["data"]["preserved_files"].as_array().unwrap();
    let saved_agents = preserved
        .iter()
        .find_map(|path| path.as_str().filter(|path| path.ends_with("/AGENTS.md")))
        .unwrap();
    let saved_cli = preserved
        .iter()
        .find_map(|path| {
            path.as_str()
                .filter(|path| path.ends_with("/specifications/CLI.md"))
        })
        .unwrap();
    assert_eq!(fs::read(root.join(saved_agents)).unwrap(), original_agents);
    assert_eq!(fs::read(root.join(saved_cli)).unwrap(), original_cli);
    assert!(
        fs::read_to_string(root.join("AGENTS.md"))
            .unwrap()
            .contains(saved_agents)
    );
    assert_eq!(fs::read(root.join("AGENTS.local.md")).unwrap(), local);
    assert!(
        workspace.specifications_status().unwrap()["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["status"] == "current")
    );
    assert_eq!(
        workspace.refresh_specifications(Uuid::new_v4()).unwrap()["changed"],
        false
    );

    let backup = temporary.path().join("科研备份.zip");
    workspace.backup(&backup).unwrap();
    let restored_path = temporary.path().join("恢复工作区");
    let restored = Workspace::restore_backup(&backup, &restored_path).unwrap();
    assert_eq!(
        fs::read(restored_path.join("AGENTS.local.md")).unwrap(),
        local
    );
    assert_eq!(
        fs::read(restored_path.join(saved_agents)).unwrap(),
        original_agents
    );
    assert_eq!(
        fs::read(restored_path.join(saved_cli)).unwrap(),
        original_cli
    );
    assert!(
        restored.specifications_status().unwrap()["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["status"] == "current")
    );
}

#[test]
fn legacy_or_invalid_specification_state_preserves_unrecognized_files() {
    use std::fs;

    for invalid in [false, true] {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("旧工作区");
        let workspace = Workspace::create(&root, "旧版规范").unwrap();
        let marker = root.join("specifications/managed-files.json");
        if invalid {
            fs::write(&marker, b"{invalid").unwrap();
        } else {
            fs::remove_file(&marker).unwrap();
        }
        fs::write(root.join("AGENTS.md"), b"custom legacy guide").unwrap();
        let result = workspace.refresh_specifications(Uuid::new_v4()).unwrap();
        let preserved = result["data"]["preserved_files"].as_array().unwrap();
        let saved = preserved
            .iter()
            .find_map(|path| path.as_str().filter(|path| path.ends_with("/AGENTS.md")))
            .unwrap();
        assert_eq!(fs::read(root.join(saved)).unwrap(), b"custom legacy guide");
        if invalid {
            let saved_marker = preserved
                .iter()
                .find_map(|path| {
                    path.as_str()
                        .filter(|path| path.ends_with("/specifications/managed-files.json"))
                })
                .unwrap();
            assert_eq!(fs::read(root.join(saved_marker)).unwrap(), b"{invalid");
        }
        assert_eq!(
            workspace.specifications_status().unwrap()["managed_state"],
            "present"
        );
    }
}

#[test]
fn reference_candidates_include_identifier_and_title_matches_without_silent_duplicates() {
    use research_core::dispatch;
    use serde_json::Value;

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "新建文献查重").unwrap();
    let [direction, first, second, weak, unrelated, relation] =
        std::array::from_fn(|_| Uuid::new_v4());
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"create", "id":direction, "kind":"category", "fields":{"title":"方向", "role":"direction"}},
        {"action":"create", "id":first, "kind":"reference", "fields":{"title":"共享论文", "type":"article", "doi":"10.1234/example", "authors":["研究者 A"], "year":2025}},
        {"action":"create", "id":second, "kind":"reference", "fields":{"title":"另一版本", "type":"preprint", "doi":"doi:10.1234/example"}},
        {"action":"create", "id":weak, "kind":"reference", "fields":{"title":"共享论文", "type":"article", "authors":["研究者 A"], "year":2025}},
        {"action":"create", "id":unrelated, "kind":"reference", "fields":{"title":"共享论文", "type":"article", "authors":["其他作者"], "year":2023}},
        {"action":"create", "id":relation, "kind":"relation", "fields":{"from_id":direction, "from_type":"category", "to_id":first, "to_type":"reference", "relation_type":"reference_link"}}
    ]})).unwrap();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"archive", "id":second, "expect_revision":workspace.record(second).unwrap().revision, "archived":true},
        {"action":"archive", "id":relation, "expect_revision":workspace.record(relation).unwrap().revision, "archived":true}
    ]})).unwrap();

    let fields = json!({"title":"共享论文", "type":"article", "doi":"https://doi.org/10.1234/EXAMPLE", "authors":["研究者 A"], "year":2025});
    let mut cursor = Value::Null;
    let mut rows = Vec::new();
    let mut revision = None;
    loop {
        let page = dispatch(
            &workspace,
            "reference candidates",
            json!({"fields":fields,"owner_id":direction,"cursor":cursor,"limit":1}),
        )
        .unwrap();
        let current = page["workspace_revision"].as_i64().unwrap();
        assert!(revision.is_none_or(|value| value == current));
        revision = Some(current);
        rows.extend(page["items"].as_array().unwrap().iter().cloned());
        cursor = page["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(rows.len(), 3);
    let find = |id| {
        rows.iter()
            .find(|row| row["record"]["id"] == json!(id))
            .unwrap()
    };
    assert!(
        find(first)["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("identifier"))
    );
    assert_eq!(find(first)["link"]["id"], json!(relation));
    assert!(!find(first)["link"]["archived_at"].is_null());
    assert!(!find(second)["record"]["archived_at"].is_null());
    assert!(
        find(weak)["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("title_author"))
    );
    assert!(
        !rows
            .iter()
            .any(|row| row["record"]["id"] == json!(unrelated))
    );

    let mut cursor = Value::Null;
    let mut others = Vec::new();
    loop {
        let page = dispatch(
            &workspace,
            "reference candidates",
            json!({"fields":fields,"exclude_id":first,"cursor":cursor,"limit":1}),
        )
        .unwrap();
        others.extend(page["items"].as_array().unwrap().iter().cloned());
        cursor = page["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(others.len(), 2);
    assert!(others.iter().all(|row| row["record"]["id"] != json!(first)));
    assert!(
        others
            .iter()
            .any(|row| row["record"]["id"] == json!(second))
    );
    assert!(others.iter().any(|row| row["record"]["id"] == json!(weak)));
    assert_eq!(
        dispatch(
            &workspace,
            "reference candidates",
            json!({"fields":fields,"exclude_id":direction})
        )
        .unwrap_err()
        .code,
        "INVALID_INPUT"
    );

    workspace.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"reference","fields":{"title":"并发文献","type":"article"}}
    ]})).unwrap();
    let stale_id = Uuid::new_v4();
    let stale = json!({"expect_workspace_revision":revision,"operations":[
        {"action":"create","id":stale_id,"kind":"reference","fields":fields}
    ]});
    assert_eq!(
        workspace
            .apply_batch(Uuid::new_v4(), stale)
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    assert_eq!(
        workspace.record(stale_id).unwrap_err().code,
        "RECORD_NOT_FOUND"
    );
    let stale_update = dispatch(
        &workspace,
        "reference update",
        json!({
            "id":first,"expect_revision":workspace.record(first).unwrap().revision,
            "expect_workspace_revision":revision,"fields":{"doi":"10.1234/changed"}
        }),
    )
    .unwrap_err();
    assert_eq!(stale_update.code, "PLAN_STALE");
    assert_eq!(
        workspace.record(first).unwrap().fields["doi"],
        "10.1234/example"
    );
}

#[test]
fn reference_candidates_normalize_url_authority_without_folding_paths_or_queries() {
    use research_core::dispatch;

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "网址查重").unwrap();
    let [first, other_path, other_query] = std::array::from_fn(|_| Uuid::new_v4());
    workspace.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"reference","id":first,"fields":{
            "title":"原始页面","type":"article","url":"https://Example.COM:443/Paper?ID=A#Top"}},
        {"action":"create","kind":"reference","id":other_path,"fields":{
            "title":"另一页面","type":"article","url":"https://example.com/paper?ID=A#Top"}},
        {"action":"create","kind":"reference","id":other_query,"fields":{
            "title":"另一参数","type":"article","url":"https://example.com/Paper?id=A#Top"}}
    ]})).unwrap();
    let page = dispatch(
        &workspace,
        "reference candidates",
        json!({"fields":{
            "title":"不同题名","url":"HTTPS://EXAMPLE.com/Paper?ID=A#Top"
        }}),
    )
    .unwrap();
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["record"]["id"], json!(first));
    assert!(
        items[0]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("url"))
    );
    let invalid = dispatch(
        &workspace,
        "reference candidates",
        json!({"fields":{
            "title":"无效网址","url":"https://:443/path"
        }}),
    )
    .unwrap_err();
    assert_eq!(invalid.code, "INVALID_FIELD");
}

#[test]
fn missing_or_incomplete_reference_index_can_be_rebuilt_without_losing_matches() {
    use research_core::dispatch;

    for replacement in [
        "",
        "CREATE TABLE reference_identifiers(record_id TEXT PRIMARY KEY);",
        "CREATE VIEW reference_identifiers AS SELECT id AS record_id FROM records;",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("工作区");
        let workspace = Workspace::create(&root, "文献索引缺失").unwrap();
        let paper = Uuid::new_v4();
        workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
            {"action":"create","kind":"reference","id":paper,"fields":{
                "title":"已有文献","type":"article","identifiers":{"doi":"10.1234/wireless"}}}
        ]})).unwrap();
        let database = root.join("data/workspace.sqlite");
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute_batch(&format!("DROP TABLE reference_identifiers; {replacement}"))
            .unwrap();
        let workspace = Workspace::open(&root).unwrap();
        let first = workspace.doctor().unwrap();
        assert!(first.healthy);
        assert_eq!(first.search_index_needs_rebuild, Some(true));
        let fields = json!({"title":"核对已有文献","url":"https://doi.org/10.1234/wireless"});
        let candidates =
            || dispatch(&workspace, "reference candidates", json!({"fields":fields})).unwrap();
        let duplicate =
            || dispatch(&workspace, "reference duplicate", json!({"fields":fields})).unwrap();
        assert_eq!(candidates()["items"][0]["record"]["id"], json!(paper));
        assert_eq!(duplicate()["id"], json!(paper));

        let second = Uuid::new_v4();
        workspace
            .apply_batch(
                Uuid::new_v4(),
                json!({"operations":[
                    {"action":"create","kind":"reference","id":second,"fields":{
                        "title":"降级期间新增的文献","type":"article","doi":"10.1234/new-paper"}}
                ]}),
            )
            .unwrap();
        let before = workspace.info().unwrap();
        assert!(!before.indexes_available);
        let original = workspace.record(paper).unwrap();
        workspace.rebuild_index().unwrap();
        assert_eq!(
            workspace.info().unwrap(),
            research_core::WorkspaceInfo {
                indexes_available: true,
                ..before
            }
        );
        assert_eq!(workspace.record(paper).unwrap(), original);
        assert_eq!(
            workspace.doctor().unwrap().search_index_needs_rebuild,
            Some(false)
        );
        assert_eq!(candidates()["items"][0]["record"]["id"], json!(paper));
        assert_eq!(duplicate()["id"], json!(paper));
        let last = dispatch(
            &workspace,
            "reference duplicate",
            json!({"fields":{"doi":"10.1234/new-paper"}}),
        )
        .unwrap();
        assert_eq!(last["id"], json!(second));
    }
}

#[test]
fn doi_matching_supports_legacy_identifier_indexes_without_rewriting_metadata() {
    use research_core::dispatch;

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "旧 DOI 索引").unwrap();
    let [paper, other] = std::array::from_fn(|_| Uuid::new_v4());
    workspace.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"reference","id":paper,"fields":{
            "title":"原始文献","type":"article","identifiers":{"DOI":"doi:   https://doi.org/10.1234/Example"}}},
        {"action":"create","kind":"reference","id":other,"fields":{
            "title":"不同文献","type":"article","identifiers":{"doi":"doi:   https://doi.org/10.1234/Example-extra"}}}
    ]})).unwrap();
    let before = workspace.record(paper).unwrap();
    {
        let db =
            rusqlite::Connection::open(workspace.root().join("data/workspace.sqlite")).unwrap();
        for (id, key) in [
            (paper, "doi:doi:   https://doi.org/10.1234/example"),
            (other, "doi:doi:   https://doi.org/10.1234/example-extra"),
        ] {
            db.execute(
                "DELETE FROM reference_identifiers WHERE record_id=?1",
                [id.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO reference_identifiers(record_id,identifier) VALUES(?1,?2)",
                rusqlite::params![id.to_string(), key],
            )
            .unwrap();
        }
    }
    let fields = json!({"title":"新题名","doi":"doi.org/10.1234/EXAMPLE"});
    let page = dispatch(&workspace, "reference candidates", json!({"fields":fields})).unwrap();
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["record"]["id"], json!(paper));
    assert!(
        items[0]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("identifier"))
    );
    assert_eq!(
        dispatch(&workspace, "reference duplicate", json!({"fields":fields})).unwrap()["id"],
        json!(paper)
    );
    assert_eq!(workspace.record(paper).unwrap(), before);

    workspace.rebuild_index().unwrap();
    let db = rusqlite::Connection::open(workspace.root().join("data/workspace.sqlite")).unwrap();
    let stored: String = db
        .query_row(
            "SELECT identifier FROM reference_identifiers WHERE record_id=?1",
            [paper.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, "doi:10.1234/example");
    drop(db);
    assert_eq!(workspace.record(paper).unwrap(), before);
    assert_eq!(
        dispatch(&workspace, "reference duplicate", json!({"fields":fields})).unwrap()["id"],
        json!(paper)
    );
    let revision = workspace.record(other).unwrap().revision;
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{"action":"update","id":other,
        "expect_revision":revision,"fields":{"identifiers":{"doi":"10.1234/example"}}}]}),
        )
        .unwrap();
    assert_eq!(
        dispatch(&workspace, "reference duplicate", json!({"fields":fields}))
            .unwrap_err()
            .code,
        "REFERENCE_CONFLICT"
    );
}

#[test]
fn doi_resolver_urls_match_identifiers_without_requiring_a_legacy_index_rebuild() {
    use research_core::dispatch;

    let temp = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temp.path().join("workspace"), "DOI 链接查重").unwrap();
    let [
        url_only,
        encoded_doi,
        other_host,
        query_url,
        empty_identifier,
    ] = std::array::from_fn(|_| Uuid::new_v4());
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"reference","id":url_only,"fields":{"title":"网址书目","type":"article",
            "url":"https://DOI.ORG:443/10.1234/A%28B%29#intro"}},
        {"action":"create","kind":"reference","id":encoded_doi,"fields":{"title":"编码书目","type":"article",
            "doi":"https://doi.org/10.4321/Alpha%2FBeta#part"}},
        {"action":"create","kind":"reference","id":other_host,"fields":{"title":"其他网站","type":"article",
            "url":"https://doi.org.example.invalid/10.1234/A%28B%29"}},
        {"action":"create","kind":"reference","id":query_url,"fields":{"title":"带参数网址","type":"article",
            "url":"https://doi.org/10.1234/A%28B%29?source=example"}},
        {"action":"create","kind":"reference","id":empty_identifier,"fields":{"title":"空标识类型","type":"article",
            "identifiers":{" ":"same"}}}
    ]})).unwrap();
    let original = workspace.record(url_only).unwrap();
    {
        let db =
            rusqlite::Connection::open(workspace.root().join("data/workspace.sqlite")).unwrap();
        db.execute(
            "DELETE FROM reference_identifiers WHERE record_id IN (?1,?2)",
            rusqlite::params![url_only.to_string(), encoded_doi.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO reference_identifiers(record_id,identifier) VALUES(?1,?2)",
            rusqlite::params![encoded_doi.to_string(), "doi:10.4321/alpha%2fbeta#part"],
        )
        .unwrap();
    }
    let fields = json!({"title":"新题名","doi":"10.1234/a(b)"});
    let page = dispatch(&workspace, "reference candidates", json!({"fields":fields})).unwrap();
    let matches = page["items"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["record"]["id"], json!(url_only));
    assert!(
        matches[0]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("identifier"))
    );
    assert_eq!(
        dispatch(&workspace, "reference duplicate", json!({"fields":fields})).unwrap()["id"],
        json!(url_only)
    );

    let fields =
        json!({"title":"另一个题名","url":"https://dx.doi.org/10.4321/alpha%2Fbeta#abstract"});
    let page = dispatch(&workspace, "reference candidates", json!({"fields":fields})).unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["record"]["id"], json!(encoded_doi));
    assert_eq!(
        dispatch(&workspace, "reference duplicate", json!({"fields":fields})).unwrap()["id"],
        json!(encoded_doi)
    );

    let invalid = json!({"title":"无效的标识","identifiers":{" ":"same"}});
    assert!(
        dispatch(
            &workspace,
            "reference candidates",
            json!({"fields":invalid})
        )
        .unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        dispatch(&workspace, "reference duplicate", json!({"fields":invalid}))
            .unwrap()
            .is_null()
    );
    workspace.rebuild_index().unwrap();
    assert_eq!(workspace.record(url_only).unwrap(), original);
    let db = rusqlite::Connection::open(workspace.root().join("data/workspace.sqlite")).unwrap();
    let stored: String = db
        .query_row(
            "SELECT identifier FROM reference_identifiers WHERE record_id=?1",
            [url_only.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, "doi:10.1234/a(b)");
}

#[test]
fn reference_connections_report_archived_paths_and_archived_sections_remain_selectable() {
    use research_core::{Kind, RecordQuery, dispatch};

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "文献关联").unwrap();
    let [
        archived_branch,
        archived_direction,
        active_branch,
        active_direction,
        topic,
        reference,
        direction_link,
        section_link,
    ] = std::array::from_fn(|_| Uuid::new_v4());
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"create", "id":archived_branch, "kind":"category", "fields":{"title":"归档分类", "role":"branch"}},
        {"action":"create", "id":archived_direction, "kind":"category", "fields":{"title":"归档分类下的方向", "role":"direction", "parent_id":archived_branch}},
        {"action":"create", "id":active_branch, "kind":"category", "fields":{"title":"活动分类", "role":"branch"}},
        {"action":"create", "id":active_direction, "kind":"category", "fields":{"title":"活动方向", "role":"direction", "parent_id":active_branch}},
        {"action":"create", "id":topic, "kind":"topic", "fields":{"title":"活动选题", "direction_id":active_direction}},
        {"action":"create", "id":reference, "kind":"reference", "fields":{"title":"共享文献", "type":"article"}}
    ]})).unwrap();
    let section = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"create", "kind":"relation", "fields":{"from_id":archived_direction, "from_type":"category", "to_id":reference, "to_type":"reference", "relation_type":"reference_link"}},
        {"action":"create", "id":direction_link, "kind":"relation", "fields":{"from_id":active_direction, "from_type":"category", "to_id":reference, "to_type":"reference", "relation_type":"reference_link"}},
        {"action":"create", "id":section_link, "kind":"relation", "fields":{"from_id":section.id, "from_type":"section", "to_id":reference, "to_type":"reference", "relation_type":"reference_link"}},
        {"action":"create", "kind":"reference_evidence", "fields":{"relation_id":section_link, "purpose":"板块依据", "locator":{"page":"5"}}},
        {"action":"create", "kind":"reference_evidence", "fields":{"relation_id":direction_link, "purpose":"方向概述"}}
    ]})).unwrap();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"archive", "id":archived_branch, "expect_revision":workspace.record(archived_branch).unwrap().revision, "archived":true},
        {"action":"archive", "id":section.id, "expect_revision":workspace.record(section.id).unwrap().revision, "archived":true}
    ]})).unwrap();

    let connections =
        dispatch(&workspace, "reference connections", json!({"id":reference})).unwrap();
    let rows = connections["items"].as_array().unwrap();
    let path_is_archived = |id| {
        rows.iter()
            .find(|row| row["owner"]["id"] == json!(id))
            .unwrap()["archived_path"]
            .clone()
    };
    assert_eq!(path_is_archived(archived_direction), json!(true));
    assert_eq!(path_is_archived(active_direction), json!(false));
    assert_eq!(path_is_archived(section.id), json!(true));
    let citation = dispatch(
        &workspace,
        "reference connections",
        json!({
            "id":reference,"owner_id":section.id,"limit":1
        }),
    )
    .unwrap();
    assert!(citation["next_cursor"].is_null());
    let found = &citation["items"][0];
    assert_eq!(found["link"]["id"], json!(section_link));
    assert_eq!(found["evidence_count"], 1);
    assert_eq!(
        found["path"].as_array().unwrap().last(),
        Some(&json!(section.title()))
    );
    assert_eq!(
        dispatch(
            &workspace,
            "reference connections",
            json!({
                "id":reference,"owner_id":topic
            })
        )
        .unwrap()["items"],
        json!([])
    );
    let sections = |include_archived| {
        dispatch(
            &workspace,
            "section list",
            json!({
                "scope_id":topic, "include_archived":include_archived, "limit":200
            }),
        )
        .unwrap()["items"]
            .as_array()
            .unwrap()
            .clone()
    };
    assert!(
        !sections(false)
            .iter()
            .any(|row| row["id"] == json!(section.id))
    );
    assert!(
        sections(true)
            .iter()
            .any(|row| row["id"] == json!(section.id))
    );
}

#[test]
fn draft_writes_and_clears_can_compare_the_complete_observed_version() {
    use research_core::{Draft, Kind, RecordQuery, dispatch};

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "草稿保护").unwrap();
    let branch = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let topic = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"create", "id":branch, "kind":"category", "fields":{"title":"分类", "role":"branch"}},
        {"action":"create", "id":direction, "kind":"category", "fields":{"title":"方向", "role":"direction", "parent_id":branch}},
        {"action":"create", "id":topic, "kind":"topic", "fields":{"title":"选题", "direction_id":direction}}
    ]})).unwrap();
    let section = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let first = workspace
        .save_draft(Draft {
            id: section.id,
            body: "之前保存的草稿".into(),
            base_revision: section.revision,
            base_hash: section.body_hash.clone(),
            saved_at: String::new(),
        })
        .unwrap();

    // The editor may now contain newer text; clearing the observed draft does not
    // depend on that newer text being equal to the old on-disk draft.
    assert_eq!(
        dispatch(
            &workspace,
            "section draft-clear",
            json!({
                "id": section.id, "expected_draft": first
            })
        )
        .unwrap(),
        json!(true)
    );
    assert_eq!(workspace.draft(section.id).unwrap(), None);

    let observed = workspace.save_draft(first.clone()).unwrap();
    let mut replacement = observed.clone();
    replacement.base_revision += 1;
    let save = |draft: &Draft, expected: Option<&Draft>| {
        let mut request = json!(draft);
        request["expected_draft"] = json!(expected);
        dispatch(&workspace, "section draft-save", request)
    };
    assert_eq!(save(&replacement, None).unwrap_err().code, "DRAFT_CONFLICT");
    let replacement: Draft =
        serde_json::from_value(save(&replacement, Some(&observed)).unwrap()).unwrap();
    assert_eq!(
        save(&replacement, Some(&observed)).unwrap(),
        json!(replacement)
    );
    assert_eq!(
        save(&first, Some(&observed)).unwrap_err().code,
        "DRAFT_CONFLICT"
    );
    assert_eq!(
        dispatch(
            &workspace,
            "section draft-clear",
            json!({
                "id": section.id, "expected_draft": observed
            })
        )
        .unwrap(),
        json!(false)
    );
    assert_eq!(
        workspace.draft(section.id).unwrap(),
        Some(replacement.clone())
    );
    assert_eq!(
        dispatch(
            &workspace,
            "section draft-clear",
            json!({
                "id": Uuid::new_v4(), "expected_draft": replacement
            })
        )
        .unwrap_err()
        .code,
        "INVALID_INPUT"
    );
    assert_eq!(workspace.draft(section.id).unwrap(), Some(replacement));
}

#[test]
fn research_overview_counts_active_scope_and_reads_only_selected_scores_and_real_sections() {
    use research_core::{Kind, RecordQuery, dispatch};
    let temporary = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temporary.path().join("工作区"), "概览验收").unwrap();
    let [
        branch,
        direction,
        topic,
        hidden,
        reference,
        score,
        child_score,
        template,
    ] = std::array::from_fn(|_| Uuid::new_v4());
    let snapshot = json!({"title":"验收评分","template_id":template,"version":1,"dimensions":[
        {"key":"value","title":"价值","min":0,"max":10,"weight":1,"direction":"higher_better","anchors":{}}
    ]});
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":branch,"kind":"category","fields":{"title":"概览分类","role":"branch"}},
        {"action":"create","id":direction,"kind":"category","fields":{"title":"概览方向","role":"direction","parent_id":branch}},
        {"action":"create","id":topic,"kind":"topic","fields":{"title":"概览选题","direction_id":direction}},
        {"action":"create","id":hidden,"kind":"topic","fields":{"title":"旧选题","direction_id":direction}},
        {"action":"create","id":reference,"kind":"reference","fields":{"title":"概览文献","type":"article"}},
        {"action":"create","kind":"relation","fields":{"from_id":direction,"from_type":"category","to_id":reference,
            "to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","id":score,"kind":"evaluation","fields":{"owner_id":direction,"owner_type":"category",
            "owner_role_at_evaluation":"direction","template_snapshot":snapshot,"scores":[{"dimension_key":"value","value":6}]}},
        {"action":"create","id":child_score,"kind":"evaluation","fields":{"owner_id":topic,"owner_type":"topic",
            "owner_role_at_evaluation":"topic","template_snapshot":snapshot,"scores":[{"dimension_key":"value","value":9}]}}
    ]})).unwrap();
    let overview = |id| dispatch(&ws, "workspace research-overview", json!({"id":id})).unwrap();
    assert!(overview(direction)["current"].is_null());
    assert_eq!(overview(direction)["child_scores"], json!([]));
    ws.select_evaluation(
        Uuid::new_v4(),
        direction,
        ws.record(direction).unwrap().revision,
        Some(score),
    )
    .unwrap();
    ws.select_evaluation(
        Uuid::new_v4(),
        topic,
        ws.record(topic).unwrap().revision,
        Some(child_score),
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
    let hypotheses = sections
        .iter()
        .find(|row| row.fields["key"] == "hypotheses")
        .unwrap();
    let private = sections
        .iter()
        .find(|row| row.fields["key"] == "personal_notes")
        .unwrap();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"archive","id":hidden,"archived":true,"expect_revision":ws.record(hidden).unwrap().revision},
        {"action":"update","id":hypotheses.id,"expect_revision":hypotheses.revision,"expect_body_hash":hypotheses.body_hash,
          "body":"# 已登记问题\n\n比较 **方案甲** 和方案乙。\n\n```text\n不进入概览\n```"},
        {"action":"update","id":private.id,"expect_revision":private.revision,"expect_body_hash":private.body_hash,"body":"私有笔记"}
    ]})).unwrap();
    let data = overview(direction);
    assert_eq!(data["references"], 1);
    assert_eq!(data["topics"], 1);
    assert_eq!(data["current"]["summary"]["score"], 6.0);
    assert_eq!(data["child_scores"][0]["summary"]["score"], 9.0);
    assert_eq!(overview(branch)["directions"], 1);
    let topic_data = overview(topic);
    let summary = topic_data["summaries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(hypotheses.id))
        .unwrap();
    let body = summary["excerpt"].as_str().unwrap();
    assert!(body.contains("方案甲") && !body.contains('*') && !body.contains("不进入概览"));
    assert!(!topic_data.to_string().contains("私有笔记"));
    assert_eq!(
        dispatch(
            &ws,
            "workspace research-overview",
            json!({"id":direction,"include_archived":true})
        )
        .unwrap()["topics"],
        2
    );
}

#[test]
fn direction_counts_each_topics_direct_and_section_references_once() {
    use research_core::{Kind, RecordQuery, dispatch};
    use serde_json::Value;

    let temporary = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temporary.path().join("工作区"), "选题文献统计").unwrap();
    let [direction, first, second, shared, section_only] = std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","id":direction,"kind":"category","fields":{"title":"方向","role":"direction"}},
        {"action":"create","id":first,"kind":"topic","fields":{"title":"第一个选题","direction_id":direction}},
        {"action":"create","id":second,"kind":"topic","fields":{"title":"第二个选题","direction_id":direction}},
        {"action":"create","id":shared,"kind":"reference","fields":{"title":"共享文献","type":"article"}},
        {"action":"create","id":section_only,"kind":"reference","fields":{"title":"板块文献","type":"article"}}
    ]})).unwrap();
    let sections = |topic| {
        ws.list_records(RecordQuery {
            kind: Some(Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap()
        .items
    };
    let first_sections = sections(first);
    let second_sections = sections(second);
    let first_section = first_sections[0].id;
    let archived_section = first_sections[1].id;
    let second_section = second_sections[0].id;
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"relation","fields":{"from_id":first,"from_type":"topic","to_id":shared,"to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":first_section,"from_type":"section","to_id":shared,"to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":archived_section,"from_type":"section","to_id":section_only,"to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":second_section,"from_type":"section","to_id":shared,"to_type":"reference","relation_type":"reference_link"}}
    ]})).unwrap();

    let overview = |include_archived| {
        dispatch(
            &ws,
            "workspace research-overview",
            json!({
                "id":direction,"include_archived":include_archived
            }),
        )
        .unwrap()
    };
    let count = |data: &Value, id: Uuid| {
        data["child_reference_counts"]
            .get(id.to_string().as_str())
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let data = overview(false);
    assert_eq!(data["references"], 0);
    assert_eq!(data["reference_total"], 2);
    assert_eq!(count(&data, first), 2);
    assert_eq!(count(&data, second), 1);
    let materials = dispatch(
        &ws,
        "relation materials",
        json!({"owner_id":direction,"to_types":["reference"]}),
    )
    .unwrap();
    assert_eq!(materials["items"].as_array().unwrap().len(), 4);
    let second_overview =
        dispatch(&ws, "workspace research-overview", json!({"id":second})).unwrap();
    assert_eq!(second_overview["references"], 0);
    assert_eq!(second_overview["reference_total"], 1);

    let catalogue = |options| dispatch(&ws, "reference catalogue", options).unwrap();
    let first_page = catalogue(json!({"owner_id":direction,"include_related":true,"limit":1}));
    let second_page = catalogue(json!({
        "owner_id":direction,"include_related":true,"limit":1,"cursor":first_page["next_cursor"]
    }));
    let found: std::collections::BTreeSet<_> = [&first_page, &second_page]
        .into_iter()
        .map(|page| Uuid::parse_str(page["items"][0]["id"].as_str().unwrap()).unwrap())
        .collect();
    assert_eq!(found, [shared, section_only].into());
    assert!(second_page["next_cursor"].is_null());
    assert_eq!(catalogue(json!({"owner_id":direction}))["items"], json!([]));
    assert_eq!(
        catalogue(json!({"owner_id":second,"include_related":true,"query":"共享"}))["items"][0]["id"],
        json!(shared)
    );

    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"archive","id":archived_section,"expect_revision":ws.record(archived_section).unwrap().revision,"archived":true}
    ]})).unwrap();
    assert_eq!(count(&overview(false), first), 1);
    assert_eq!(count(&overview(true), first), 2);
    assert_eq!(overview(false)["reference_total"], 1);
    assert_eq!(overview(true)["reference_total"], 2);
    let active = catalogue(json!({"owner_id":first,"include_related":true}));
    assert_eq!(active["items"].as_array().unwrap().len(), 1);
    assert_eq!(active["items"][0]["id"], json!(shared));
    let including_archived =
        catalogue(json!({"owner_id":first,"include_related":true,"include_archived":true}));
    assert_eq!(including_archived["items"].as_array().unwrap().len(), 2);

    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"archive","id":shared,"expect_revision":ws.record(shared).unwrap().revision,"archived":true},
        {"action":"archive","id":second,"expect_revision":ws.record(second).unwrap().revision,"archived":true}
    ]})).unwrap();
    assert_eq!(count(&overview(false), first), 0);
    assert_eq!(count(&overview(false), second), 0);
    assert_eq!(count(&overview(true), first), 2);
    assert_eq!(count(&overview(true), second), 1);
}

#[test]
fn home_activity_uses_actual_order_and_hides_archived_branches_and_builtin_content() {
    use research_core::dispatch;

    let temporary = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temporary.path().join("工作区"), "首页活动").unwrap();
    let empty = dispatch(&ws, "workspace home-activity", json!({})).unwrap();
    assert_eq!(empty["modified"], json!([]));
    assert_eq!(empty["visited"], json!([]));

    let [
        branch,
        hidden_direction,
        hidden_topic,
        visible_direction,
        visible_topic,
        reference,
        archived_reference,
    ] = std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":branch,"kind":"category","fields":{"title":"归档分类","role":"branch"}},
        {"action":"create","id":hidden_direction,"kind":"category","fields":{"title":"隐藏方向","role":"direction","parent_id":branch}},
        {"action":"create","id":hidden_topic,"kind":"topic","fields":{"title":"隐藏选题","direction_id":hidden_direction}},
        {"action":"create","id":visible_direction,"kind":"category","fields":{"title":"可见方向","role":"direction"}},
        {"action":"create","id":visible_topic,"kind":"topic","fields":{"title":"可见选题","direction_id":visible_direction}},
        {"action":"create","id":reference,"kind":"reference","fields":{"title":"可见文献","type":"article"}},
        {"action":"create","id":archived_reference,"kind":"reference","fields":{"title":"旧文献","type":"article"}}
    ]})).unwrap();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"archive","id":branch,"expect_revision":ws.record(branch).unwrap().revision,"archived":true},
        {"action":"archive","id":archived_reference,"expect_revision":ws.record(archived_reference).unwrap().revision,"archived":true},
        {"action":"update","id":visible_direction,"expect_revision":ws.record(visible_direction).unwrap().revision,"fields":{"summary":"最近修改"}}
    ]})).unwrap();
    let activity=dispatch(&ws,"workspace home-activity",json!({
        "visited_ids":[hidden_topic, reference, Uuid::new_v4(), visible_topic, reference, archived_reference]
    })).unwrap();
    assert_eq!(activity["reference_count"], 1);
    let visited = activity["visited"].as_array().unwrap();
    assert_eq!(visited.len(), 2);
    assert_eq!(visited[0]["record"]["id"], json!(reference));
    assert_eq!(visited[1]["path"], json!(["可见方向", "可见选题"]));
    let edited = activity["modified"].as_array().unwrap();
    assert_eq!(edited.len(), 3);
    assert_eq!(edited[0]["record"]["id"], json!(visible_direction));
    assert!(edited.iter().all(|row| row["record"]["kind"] != "section"));
}

#[test]
fn two_workspaces_keep_drafts_assets_templates_and_tasks_bound_to_their_origin() {
    use research_core::{AttachmentAdd, Draft, Kind, RecordQuery};
    use std::fs;
    let temporary = tempfile::tempdir().unwrap();
    let owner = Uuid::new_v4();
    let template_id = Uuid::new_v4();
    let prepare = |name: &str, section_title: &str| {
        let workspace = Workspace::create(temporary.path().join(name), name).unwrap();
        let template =
            serde_json::from_value(json!({"id":template_id,"version":1,"kind":"content",
            "title":name,"applicable_to":["direction"],"definition":{"sections":[
                {"key":"overview","title":section_title,"tracked":true,"personal":false}
            ]}}))
            .unwrap();
        workspace
            .create_template_version(Uuid::new_v4(), template)
            .unwrap();
        workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"create","kind":"category","id":owner,
            "fields":{"role":"direction","title":name,"content_template_id":template_id,"content_template_version":1}}]})).unwrap();
        let section = workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Section),
                scope_id: Some(owner),
                ..Default::default()
            })
            .unwrap()
            .items
            .remove(0);
        let attachment_file = temporary.path().join(format!("{name}.txt"));
        fs::write(&attachment_file, name).unwrap();
        workspace
            .add_attachments(
                Uuid::new_v4(),
                AttachmentAdd {
                    paths: vec![attachment_file],
                    owner_id: Some(owner),
                    expect_revision: None,
                    folder_id: None,
                },
            )
            .unwrap();
        let attachment = workspace
            .list_records(RecordQuery {
                kind: Some(Kind::Attachment),
                ..Default::default()
            })
            .unwrap()
            .items
            .remove(0);
        (workspace, section, attachment)
    };
    let (first, first_section, first_attachment) = prepare("工作区甲", "甲的板块");
    let (second, second_section, second_attachment) = prepare("工作区乙", "乙的板块");
    assert_eq!(first_section.id, second_section.id);
    assert_ne!(
        first.info().unwrap().workspace_id,
        second.info().unwrap().workspace_id
    );
    let draft = first
        .save_draft(Draft {
            id: first_section.id,
            body: "仅在甲的未发布内容".into(),
            base_revision: first_section.revision,
            base_hash: first_section.body_hash,
            saved_at: String::new(),
        })
        .unwrap();
    let options = serde_json::from_value(json!({"target_id":owner,"create_topics":true})).unwrap();
    let task = first.register_task(Uuid::new_v4(), options).unwrap();
    let in_flight = first.clone();
    drop(first);
    let active = Workspace::open(second.root()).unwrap();
    assert_eq!(active.record(owner).unwrap().title(), "工作区乙");
    assert_eq!(
        active.markdown(second_section.id).unwrap().record.title(),
        "乙的板块"
    );
    assert!(active.draft(second_section.id).unwrap().is_none());
    assert_eq!(
        active.research_task(task.payload.task_id).unwrap_err().code,
        "TASK_NOT_FOUND"
    );
    let delayed_archive = temporary.path().join("甲工作区延后导出的任务.zip");
    in_flight
        .export_task(task.payload.task_id, &delayed_archive)
        .unwrap();
    assert!(delayed_archive.exists());
    let reopen = Workspace::open(in_flight.root()).unwrap();
    assert_eq!(reopen.draft(first_section.id).unwrap(), Some(draft));
    assert_eq!(
        reopen.markdown(first_section.id).unwrap().record.title(),
        "甲的板块"
    );
    assert_eq!(
        reopen
            .research_task(task.payload.task_id)
            .unwrap()
            .output_status,
        "exported"
    );
    for (workspace, attachment, name) in [
        (reopen, first_attachment, "工作区甲"),
        (active, second_attachment, "工作区乙"),
    ] {
        let path = temporary.path().join(format!("另存{name}.txt"));
        workspace.export_attachment(attachment.id, &path).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), name);
        assert!(workspace.doctor().unwrap().healthy);
    }
}

#[test]
fn creates_an_empty_portable_workspace_with_builtin_templates() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("研究调研 工作区");
    let workspace = Workspace::create(&path, "研究调研").unwrap();
    let initial = workspace.info().unwrap();

    drop(workspace);
    let reopened = Workspace::open(&path).unwrap();
    assert_eq!(reopened.info().unwrap(), initial);
    assert_eq!(initial.name, "研究调研");
    assert_eq!(initial.schema_version, 1);
    assert_eq!(initial.workspace_revision, 0);
    assert_eq!(initial.category_count, 0);
    assert_eq!(initial.topic_count, 0);
    assert_eq!(initial.reference_count, 0);

    let templates = reopened.templates().unwrap();
    assert_eq!(templates.len(), 7);
    let directions = templates
        .iter()
        .find(|item| item.applicable_to == ["direction"] && item.kind == "content")
        .unwrap();
    assert_eq!(
        directions.definition["sections"].as_array().unwrap().len(),
        17
    );
    assert!(path.join("AGENTS.md").is_file());
    assert!(path.join("workspace.json").is_file());
    assert!(path.join("data/workspace.sqlite").is_file());
    assert!(path.join("content").is_dir());
    assert!(path.join("assets/sha256").is_dir());
}

#[test]
fn creates_a_direction_and_topic_under_their_legal_parents_and_replays_a_batch() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("分类与选题");
    let workspace = Workspace::create(&path, "个人研究").unwrap();
    let branch = Uuid::new_v4();
    let direction = Uuid::new_v4();
    let topic = Uuid::new_v4();
    let operation = Uuid::new_v4();
    let request = json!({"operations": [
        {"action": "create", "kind": "category", "id": branch, "fields": {"title":"计算机科学","role":"branch"}},
        {"action": "create", "kind": "category", "id": direction, "fields": {"title":"无线感知","role":"direction","parent_id":branch}},
        {"action": "create", "kind": "topic", "id":topic, "fields":{"title":"跨设备活动识别","direction_id":direction}}
    ]});
    let result = workspace.apply_batch(operation, request.clone()).unwrap();
    assert_eq!(result["workspace_revision"], 1);
    assert_eq!(workspace.apply_batch(operation, request).unwrap(), result);
    let rejected = workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"create","kind":"topic","fields":{"title":"非法归属","direction_id":branch}}
    ]})).unwrap_err();
    assert_eq!(rejected.code, "INVALID_PARENT");
    let same_name = workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"topic","fields":{"title":"跨设备活动识别","direction_id":direction}}
    ]})).unwrap_err();
    assert_eq!(same_name.code, "DUPLICATE_RECORD");

    drop(workspace);
    let workspace = Workspace::open(&path).unwrap();
    assert_eq!(
        workspace.record(direction).unwrap().fields["parent_id"],
        json!(branch)
    );
    assert_eq!(
        workspace.record(topic).unwrap().fields["direction_id"],
        json!(direction)
    );
    let sections = workspace
        .list_records(research_core::RecordQuery {
            kind: Some(research_core::Kind::Section),
            scope_id: Some(topic),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(sections.items.len(), 15);
    for section in sections.items {
        assert!(section.body_path.is_none() && section.body_hash.is_none());
        assert_eq!(
            workspace.markdown(section.id).unwrap().state,
            "unregistered"
        );
    }
    assert_eq!(workspace.info().unwrap().workspace_revision, 1);
}

#[test]
fn markdown_roundtrip_indexes_chinese_and_keeps_external_edits_on_conflict() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("内容保存");
    let workspace = Workspace::create(&path, "个人研究").unwrap();
    let direction = Uuid::new_v4();
    let reference = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations": [
        {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"无线感知","keywords":["协同探测"],"content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}},
        {"action":"create","kind":"reference","id":reference,"fields":{"type":"article","title":"信号检测文献"}}
    ]})).unwrap();
    let attachment_file = temporary.path().join("测量结果.txt");
    std::fs::write(&attachment_file, "合成测量值").unwrap();
    workspace
        .add_attachments(
            Uuid::new_v4(),
            research_core::AttachmentAdd {
                paths: vec![attachment_file],
                owner_id: Some(direction),
                expect_revision: None,
                folder_id: None,
            },
        )
        .unwrap();
    let attachment = workspace
        .list_records(research_core::RecordQuery {
            kind: Some(research_core::Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let section = workspace
        .list_records(research_core::RecordQuery {
            kind: Some(research_core::Kind::Section),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .find(|section| section.fields["key"] == "frontier")
        .unwrap();
    let request = |revision, hash: &Option<String>, body| {
        json!({"operations": [
            {"action":"update","id":section.id,"expect_revision":revision,"expect_body_hash":hash,"body":body}
        ]})
    };
    let body = "# 前沿\n已有原文证据与调度方法。\n";
    workspace
        .apply_batch(
            Uuid::new_v4(),
            request(section.revision, &section.body_hash, body),
        )
        .unwrap();
    let saved = workspace.markdown(section.id).unwrap();
    assert_eq!(saved.body.as_deref(), Some(body));
    let editor_text = "界面中的旧草稿";
    let draft = workspace
        .save_draft(research_core::Draft {
            id: section.id,
            body: editor_text.into(),
            base_revision: saved.record.revision,
            base_hash: saved.record.body_hash.clone(),
            saved_at: String::new(),
        })
        .unwrap();
    let hits = workspace
        .search(research_core::SearchQuery {
            query: "证据".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(hits.items.iter().any(|hit| hit.record.id == section.id));
    let markdown_path = path.join(saved.record.body_path.as_deref().unwrap());
    let external = "# 外部编辑\n更新待查原文。\n";
    std::fs::write(&markdown_path, external).unwrap();
    let error = workspace
        .apply_batch(
            Uuid::new_v4(),
            request(saved.record.revision, &saved.record.body_hash, editor_text),
        )
        .unwrap_err();
    assert_eq!(error.code, "BODY_CONFLICT");
    assert_eq!(std::fs::read_to_string(&markdown_path).unwrap(), external);
    let registered = workspace.register_external_markdown(section.id).unwrap();
    assert_eq!(registered.record.revision, saved.record.revision + 1);
    assert_eq!(registered.record.source, "external_edit");
    assert_eq!(
        registered.record.fields["verification_status"],
        "unverified"
    );
    drop(workspace);
    let reopened = Workspace::open(&path).unwrap();
    assert_eq!(reopened.draft(section.id).unwrap(), Some(draft));
    assert_eq!(
        reopened.markdown(section.id).unwrap().body.as_deref(),
        Some(external)
    );
    let hits = reopened
        .search(research_core::SearchQuery {
            query: "待查".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(hits.items.iter().any(|hit| hit.record.id == section.id));
    let find = |query: &str| {
        reopened
            .search(research_core::SearchQuery {
                query: query.into(),
                ..Default::default()
            })
            .unwrap()
            .items
    };
    for (query, id) in [
        ("无线", direction),
        ("协同", direction),
        ("信号检测", reference),
        ("测量结果", attachment.id),
    ] {
        let items = find(query);
        let hit = items.iter().find(|hit| hit.record.id == id).unwrap();
        assert_eq!(
            hit.path.last().map(String::as_str),
            Some(hit.record.title())
        );
    }
    let mut remove = json!({"operations":[{"action":"delete","id":reference,"expect_revision":reopened.record(reference).unwrap().revision}]});
    let preview = reopened.preview_batch(remove.clone()).unwrap();
    remove["expect_workspace_revision"] = preview["workspace_revision"].clone();
    remove["operations"][0]["confirmed"] = json!(true);
    reopened.apply_batch(Uuid::new_v4(), remove).unwrap();
    assert!(find("信号检测").is_empty());
}

#[test]
fn a_moved_workspace_recovers_its_deep_tree_files_relations_and_search_index() {
    use research_core::{AttachmentAdd, Kind, RecordQuery, SearchQuery};
    use std::fs;

    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("源工作区");
    let workspace = Workspace::create(&source, "移动用工作区").unwrap();
    let mut parent = None;
    let mut operations = Vec::new();
    for depth in 0..20 {
        let id = Uuid::new_v4();
        operations.push(
            json!({"action":"create","kind":"category","id":id,"fields":{
                "role":"branch","title":format!("深层分类 {depth}"),"parent_id":parent
            }}),
        );
        parent = Some(id);
    }
    let direction = Uuid::new_v4();
    operations.push(
        json!({"action":"create","kind":"category","id":direction,"fields":{
            "role":"direction","title":"深层方向","parent_id":parent,"content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1
        }}),
    );
    workspace
        .apply_batch(Uuid::new_v4(), json!({"operations":operations}))
        .unwrap();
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
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"update","id":section.id,
        "expect_revision":section.revision,"expect_body_hash":section.body_hash,"body":"独立检索词：迁移青石"}]})).unwrap();
    let input = temporary.path().join("可迁移 附件.txt");
    fs::write(&input, "材料字节").unwrap();
    workspace
        .add_attachments(
            Uuid::new_v4(),
            AttachmentAdd {
                paths: vec![input.clone()],
                owner_id: Some(direction),
                expect_revision: None,
                folder_id: None,
            },
        )
        .unwrap();
    fs::remove_file(input).unwrap();
    let identity = workspace.info().unwrap();
    let body_hash = workspace.record(section.id).unwrap().body_hash;
    let attachments = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Attachment),
            ..Default::default()
        })
        .unwrap()
        .items;
    fs::rename(&source, temporary.path().join("移动 后的科研目录")).unwrap();
    let moved = Workspace::open(temporary.path().join("移动 后的科研目录")).unwrap();
    assert_eq!(moved.info().unwrap(), identity);
    assert_eq!(moved.path_titles(direction).unwrap().len(), 21);
    assert_eq!(moved.record(section.id).unwrap().body_hash, body_hash);
    let deep_tree = moved.tree(Default::default()).unwrap();
    assert!(deep_tree.iter().any(|row| row.record.id == direction
        && row.depth == 20
        && row.record.fields["role"] == "direction"));
    assert!(deep_tree.iter().any(|row| row.record.id == parent.unwrap()
        && row.depth == 19
        && row.record.fields["role"] == "branch"));
    assert!(moved.doctor().unwrap().healthy);
    let result = temporary.path().join("另存后的附件.txt");
    moved.export_attachment(attachments[0].id, &result).unwrap();
    assert_eq!(fs::read_to_string(result).unwrap(), "材料字节");
    assert_eq!(
        moved
            .list_records(RecordQuery {
                kind: Some(Kind::Relation),
                scope_id: Some(direction),
                ..Default::default()
            })
            .unwrap()
            .items[0]
            .fields["to_id"],
        json!(attachments[0].id)
    );

    rusqlite::Connection::open(moved.root().join("data/workspace.sqlite"))
        .unwrap()
        .execute_batch(
            "DROP TABLE search_index; CREATE TABLE search_index (record_id TEXT PRIMARY KEY);",
        )
        .unwrap();
    assert_eq!(
        moved
            .search(SearchQuery {
                query: "青石".into(),
                ..Default::default()
            })
            .unwrap_err()
            .code,
        "INDEX_UNAVAILABLE"
    );
    let report = moved.doctor().unwrap();
    assert!(report.healthy);
    assert_eq!(report.search_index_needs_rebuild, Some(true));
    let revision = moved.record(section.id).unwrap().revision;
    moved.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":section.id,"expect_revision":revision,"fields":{"title":"待索引的板块名称"}}
    ]})).unwrap();
    let before_rebuild = moved.record(section.id).unwrap();
    assert_eq!(before_rebuild.revision, revision + 1);
    assert_eq!(before_rebuild.title(), "待索引的板块名称");
    moved.rebuild_index().unwrap();
    assert_eq!(
        moved.doctor().unwrap().search_index_needs_rebuild,
        Some(false)
    );
    assert_eq!(moved.record(section.id).unwrap(), before_rebuild);
    let hits = moved
        .search(SearchQuery {
            query: "青石".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(hits.items.iter().any(|hit| hit.record.id == section.id));
    assert_eq!(moved.record(section.id).unwrap().body_hash, body_hash);
    let mut removal = json!({"operations":[
        {"action":"delete","id":section.id,"expect_revision":before_rebuild.revision}
    ]});
    removal["expect_workspace_revision"] =
        moved.preview_batch(removal.clone()).unwrap()["workspace_revision"].clone();
    removal["operations"][0]["confirmed"] = json!(true);
    moved.apply_batch(Uuid::new_v4(), removal).unwrap();
    let deleted = moved.record(section.id).unwrap();
    moved
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"restore","id":section.id,"expect_revision":deleted.revision}
            ]}),
        )
        .unwrap();
    assert!(
        moved
            .search(SearchQuery {
                query: "青石".into(),
                ..Default::default()
            })
            .unwrap()
            .items
            .iter()
            .any(|hit| hit.record.id == section.id)
    );
    let outgoing = temporary.path().join("深层分支.zip");
    moved
        .export_data(research_core::ExportRequest {
            path: outgoing.clone(),
            format: research_core::ExportFormat::Zip,
            scope: research_core::ExportScope {
                roots: vec![deep_tree[0].record.id],
                ..Default::default()
            },
            limits: Default::default(),
        })
        .unwrap();
    let receiver =
        Workspace::create(temporary.path().join("深层导入目标"), "深层导出复核").unwrap();
    let request: research_core::ImportRequest =
        serde_json::from_value(json!({"path":outgoing})).unwrap();
    let plan = receiver.preview_import(request.clone()).unwrap()["plan"]
        .as_str()
        .unwrap()
        .to_owned();
    receiver
        .apply_import(Uuid::new_v4(), request, plan)
        .unwrap();
    assert_eq!(receiver.path_titles(direction).unwrap().len(), 21);
}

#[test]
fn refuses_unsupported_workspace_versions_without_modifying_their_files() {
    use std::fs;
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("不兼容版本");
    let workspace = Workspace::create(&path, "版本校验").unwrap();
    let manifest_path = path.join("workspace.json");
    let original_manifest = fs::read(&manifest_path).unwrap();
    let database = path.join("data/workspace.sqlite");
    let original = fs::read(&database).unwrap();
    let mut manifest: serde_json::Value = serde_json::from_slice(&original_manifest).unwrap();
    for version in [0, 999] {
        manifest["schema_version"] = json!(version);
        let header = serde_json::to_vec(&manifest).unwrap();
        fs::write(&manifest_path, &header).unwrap();
        let opened = Workspace::open(&path).unwrap_err();
        assert_eq!(opened.code, "WORKSPACE_VERSION_UNSUPPORTED");
        assert_eq!(opened.details["found"], version);
        assert_eq!(opened.details["supported"], 1);
        assert_eq!(workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{"action":"create","kind":"category","fields":{"title":"禁止写入","role":"branch"}}]}))
            .unwrap_err().code, "WORKSPACE_VERSION_UNSUPPORTED");
        assert_eq!(fs::read(&manifest_path).unwrap(), header);
        assert_eq!(fs::read(&database).unwrap(), original);
    }
    fs::write(&manifest_path, original_manifest).unwrap();
    assert!(Workspace::open(&path).unwrap().doctor().unwrap().healthy);
}

#[test]
fn directory_attachments_keep_their_hierarchy_and_remain_usable_after_source_removal() {
    use research_core::{AttachmentAdd, Kind, RecordQuery};
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("附件管理"), "附件夹具").unwrap();
    let owner = Uuid::new_v4();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"create","kind":"category","id":owner,
        "fields":{"role":"direction","title":"附件方向"}}]}),
    )
    .unwrap();
    let input = temp.path().join("批量附件");
    let nested = input.join("数据子目录");
    fs::create_dir_all(&nested).unwrap();
    let sample_wav = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x40\x1f\x00\x00\x40\x1f\x00\x00\x01\x00\x08\x00data\x00\x00\x00\x00";
    let data: [(&str, &[u8], &str, bool); 7] = [
        ("说明.md", "文本预览".as_bytes(), "text", false),
        ("图像.gif", b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;", "image", false),
        ("论文.pdf", b"%PDF-1.4\n%%EOF\n", "pdf", true),
        ("观测.bin", &[0, 23, 137, 252], "other", false),
        ("声音.WAV", sample_wav, "other", true),
        ("脚本.cmd", b"REM dummy, never execute", "other", false),
        ("伪装扩展名.wav", b"MZ simulated header only", "other", false),
    ];
    for (name, bytes, _, _) in data {
        fs::write(nested.join(name), bytes).unwrap();
    }
    ws.add_attachments(
        Uuid::new_v4(),
        AttachmentAdd {
            paths: vec![input.clone()],
            owner_id: Some(owner),
            expect_revision: None,
            folder_id: None,
        },
    )
    .unwrap();
    for (name, _, _, _) in data {
        fs::remove_file(nested.join(name)).unwrap();
    }
    fs::remove_dir(nested).unwrap();
    fs::remove_dir(input).unwrap();
    let records = |kind| {
        ws.list_records(RecordQuery {
            kind: Some(kind),
            ..Default::default()
        })
        .unwrap()
        .items
    };
    let folders = ws.attachment_folders(owner).unwrap();
    assert_eq!(folders.len(), 2);
    assert_eq!(folders.len(), records(Kind::AttachmentFolder).len());
    let top = folders
        .iter()
        .find(|item| item.title() == "批量附件")
        .unwrap();
    let child = folders
        .iter()
        .find(|item| item.title() == "数据子目录")
        .unwrap();
    assert_eq!(child.fields["parent_folder_id"], json!(top.id));
    let links = records(Kind::Relation);
    assert_eq!(links.len(), data.len());
    assert!(
        links
            .iter()
            .all(|item| item.fields["folder_id"] == json!(child.id))
    );
    let attachments = records(Kind::Attachment);
    for (name, bytes, format, system_open) in data {
        let asset = attachments
            .iter()
            .find(|item| item.title() == name)
            .unwrap();
        let preview = ws.attachment_preview(asset.id).unwrap();
        assert_eq!(preview["format"], format);
        assert_eq!(
            preview["system_open"].as_bool().unwrap_or(false),
            system_open
        );
        let outgoing = temp.path().join(format!("另存-{name}"));
        ws.export_attachment(asset.id, &outgoing).unwrap();
        assert_eq!(fs::read(outgoing).unwrap(), bytes);
        if system_open {
            let copy = ws.associated_attachment_copy(asset.id).unwrap();
            let extension = if format == "pdf" { "pdf" } else { "wav" };
            assert_eq!(copy.extension().unwrap(), extension);
            assert!(copy.starts_with(ws.root().join(".workspace/cache/open")));
            assert_eq!(fs::read(&copy).unwrap(), bytes);
            assert_eq!(ws.associated_attachment_copy(asset.id).unwrap(), copy);
            fs::write(copy, "系统程序生成的不同副本").unwrap();
            assert_eq!(
                ws.associated_attachment_copy(asset.id).unwrap_err().code,
                "ASSET_FAULT"
            );
            assert_eq!(
                ws.attachment_info(asset.id).unwrap().availability,
                "available"
            );
        } else if format == "other" {
            assert_eq!(
                ws.associated_attachment_copy(asset.id).unwrap_err().code,
                "ATTACHMENT_OPEN_UNSUPPORTED"
            );
        }
    }
    assert!(ws.doctor().unwrap().healthy);
}

#[test]
fn managed_attachment_folders_and_batch_save_keep_owner_scope_and_file_bytes() {
    use research_core::{AttachmentAdd, Kind, RecordQuery};
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("工作区"), "附件批量管理").unwrap();
    let owner = Uuid::new_v4();
    let other = Uuid::new_v4();
    let folder = Uuid::new_v4();
    let destination = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","id":owner,"kind":"category","fields":{"title":"附件方向","role":"direction"}},
        {"action":"create","id":other,"kind":"category","fields":{"title":"另一方向","role":"direction"}},
        {"action":"create","id":folder,"kind":"attachment_folder","fields":{"title":"原文件夹","owner_id":owner,"owner_type":"category"}},
        {"action":"create","id":destination,"kind":"attachment_folder","fields":{"title":"目标文件夹","owner_id":owner,"owner_type":"category"}}
    ]})).unwrap();
    let first = temp.path().join("初始一.txt");
    let second = temp.path().join("初始二.txt");
    fs::write(&first, b"first-asset").unwrap();
    fs::write(&second, b"second-asset").unwrap();
    ws.add_attachments(
        Uuid::new_v4(),
        AttachmentAdd {
            paths: vec![first, second],
            owner_id: Some(owner),
            expect_revision: None,
            folder_id: Some(folder),
        },
    )
    .unwrap();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"update","id":folder,"expect_revision":ws.record(folder).unwrap().revision,"fields":{"title":"改名后"}},
        {"action":"move","id":folder,"expect_revision":ws.record(folder).unwrap().revision,"parent_id":destination}
    ]})).unwrap();
    assert_eq!(ws.record(folder).unwrap().title(), "改名后");
    assert_eq!(ws.record(folder).unwrap().scope_id, Some(destination));
    let links = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(owner),
            ..Default::default()
        })
        .unwrap()
        .items;
    let first_link = &links[0];
    let second_link = &links[1];
    let first_id: Uuid = serde_json::from_value(first_link.fields["to_id"].clone()).unwrap();
    let second_id: Uuid = serde_json::from_value(second_link.fields["to_id"].clone()).unwrap();
    let foreign = Uuid::new_v4();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"update","id":first_link.id,"expect_revision":first_link.revision,
         "fields":{"folder_id":null,"display_name_override":"DATA","note":null}},
        {"action":"update","id":second_link.id,"expect_revision":second_link.revision,
         "fields":{"display_name_override":"data.txt"}},
        {"action":"create","id":foreign,"kind":"relation","fields":{"from_id":other,"from_type":"category",
         "to_id":first_id,"to_type":"attachment","relation_type":"attachment_link","display_name_override":"../CON"}}
    ]})).unwrap();
    assert!(ws.record(first_link.id).unwrap().fields["folder_id"].is_null());
    assert_eq!(
        ws.record(second_link.id).unwrap().fields["folder_id"],
        json!(folder)
    );
    let bytes = |id| {
        fs::read(
            ws.root()
                .join(ws.attachment_info(id).unwrap().relative_path),
        )
        .unwrap()
    };
    let attached = ws.record(first_id).unwrap();
    let asset_before = ws.attachment_info(first_id).unwrap();
    let location = ws.verified_attachment_location(first_id).unwrap();
    let original_bytes = fs::read(&location).unwrap();
    let other_use = ws.record(foreign).unwrap();
    ws.apply_batch(Uuid::new_v4(),json!({"operations":[{
        "action":"update","id":first_id,"expect_revision":attached.revision,"fields":{
            "display_name":"共享附件资料","description":"校验说明","source_note":"采集来源","tags":["实验"]
        }
    }]})).unwrap();
    let renamed = ws.record(first_id).unwrap();
    assert_eq!(renamed.title(), "共享附件资料");
    assert_eq!(renamed.fields["description"], "校验说明");
    assert_eq!(renamed.fields["source_note"], "采集来源");
    assert_eq!(renamed.fields["tags"], json!(["实验"]));
    assert_eq!(ws.attachment_info(first_id).unwrap(), asset_before);
    assert_eq!(ws.verified_attachment_location(first_id).unwrap(), location);
    assert_eq!(fs::read(&location).unwrap(), original_bytes);
    let other_use_after = ws.record(foreign).unwrap();
    assert_eq!(other_use_after.fields, other_use.fields);
    assert_eq!(other_use_after.revision, other_use.revision);
    let info = ws.info().unwrap();
    let outgoing = temp.path().join("批量另存");
    let result = ws
        .export_attachment_links(
            owner,
            vec![first_link.id, second_link.id, first_link.id],
            &outgoing,
        )
        .unwrap();
    assert_eq!(result["records"], 2);
    assert_eq!(
        fs::read(outgoing.join("DATA.txt")).unwrap(),
        bytes(first_id)
    );
    assert_eq!(
        fs::read(outgoing.join("data (2).txt")).unwrap(),
        bytes(second_id)
    );
    assert_eq!(ws.info().unwrap(), info);
    assert_eq!(
        ws.export_attachment_links(owner, vec![first_link.id], &outgoing)
            .unwrap_err()
            .code,
        "OUTPUT_EXISTS"
    );
    let invalid = temp.path().join("不应生成");
    assert_eq!(
        ws.export_attachment_links(owner, vec![first_link.id, foreign], &invalid)
            .unwrap_err()
            .code,
        "INVALID_TARGET"
    );
    assert!(!invalid.exists());
    let safe = temp.path().join("规范化名称");
    ws.export_attachment_links(other, vec![foreign], &safe)
        .unwrap();
    assert_eq!(fs::read(safe.join("_CON.txt")).unwrap(), bytes(first_id));
    let damaged = ws
        .root()
        .join(ws.attachment_info(second_id).unwrap().relative_path);
    fs::write(damaged, b"corrupt").unwrap();
    assert_eq!(
        ws.verified_attachment_location(second_id).unwrap_err().code,
        "ASSET_UNAVAILABLE"
    );
    assert_eq!(
        ws.export_attachment_links(owner, vec![first_link.id, second_link.id], &invalid)
            .unwrap_err()
            .code,
        "ASSET_UNAVAILABLE"
    );
    assert!(!invalid.exists());
}

#[test]
fn removing_an_attachment_folder_can_move_or_unlink_items_without_removing_shared_assets() {
    use research_core::{AttachmentAdd, Kind, RecordQuery};
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("工作区"), "附件文件夹回收").unwrap();
    let [owner, other, parent, folder, nested, shared_link] =
        std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","id":owner,"kind":"category","fields":{"title":"方向甲","role":"direction"}},
        {"action":"create","id":other,"kind":"category","fields":{"title":"方向乙","role":"direction"}},
        {"action":"create","id":parent,"kind":"attachment_folder","fields":{"title":"上级","owner_id":owner,"owner_type":"category"}},
        {"action":"create","id":folder,"kind":"attachment_folder","fields":{"title":"待移除","owner_id":owner,"owner_type":"category","parent_folder_id":parent}},
        {"action":"create","id":nested,"kind":"attachment_folder","fields":{"title":"子文件夹","owner_id":owner,"owner_type":"category","parent_folder_id":folder}}
    ]})).unwrap();
    let input = temp.path().join("原文件.txt");
    let contents = b"shared file contents";
    fs::write(&input, contents).unwrap();
    ws.add_attachments(
        Uuid::new_v4(),
        AttachmentAdd {
            paths: vec![input],
            owner_id: Some(owner),
            expect_revision: None,
            folder_id: Some(nested),
        },
    )
    .unwrap();
    let link = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(owner),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let attachment: Uuid = serde_json::from_value(link.fields["to_id"].clone()).unwrap();
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"update","id":link.id,"expect_revision":link.revision,"fields":{"display_name_override":"本处名称"}},
        {"action":"create","id":shared_link,"kind":"relation","fields":{"from_id":other,"from_type":"category",
         "to_id":attachment,"to_type":"attachment","relation_type":"attachment_link"}}
    ]})).unwrap();
    let blob = ws
        .root()
        .join(ws.attachment_info(attachment).unwrap().relative_path);
    let shared_before = ws.record(shared_link).unwrap();

    for disposition in ["move_to_parent", "unlink"] {
        let mut request = json!({"operations":[{"action":"delete","id":folder,
            "expect_revision":ws.record(folder).unwrap().revision,"attachment_disposition":disposition
        }]});
        let preview = ws.preview_batch(request.clone()).unwrap();
        let summary = &preview["results"][0];
        assert_eq!(summary["folder_count"], 2);
        assert_eq!(summary["attachments"].as_array().unwrap().len(), 1);
        assert_eq!(summary["attachments"][0]["link_id"], json!(link.id));
        assert_eq!(summary["attachments"][0]["title"], "本处名称");
        assert_eq!(
            ws.record(link.id).unwrap().fields["folder_id"],
            json!(nested)
        );
        assert!(ws.record(folder).unwrap().deleted_at.is_none());
        assert_eq!(
            ws.apply_batch(Uuid::new_v4(), request.clone())
                .unwrap_err()
                .code,
            "CONFIRMATION_REQUIRED"
        );

        request["operations"][0]["confirmed"] = json!(true);
        request["expect_workspace_revision"] = preview["workspace_revision"].clone();
        let operation = Uuid::new_v4();
        ws.apply_batch(operation, request.clone()).unwrap();
        assert_eq!(ws.record(folder).unwrap().delete_batch_id, Some(operation));
        assert_eq!(ws.record(nested).unwrap().delete_batch_id, Some(operation));
        let updated = ws.record(link.id).unwrap();
        assert_eq!(
            ws.record(shared_link).unwrap().revision,
            shared_before.revision
        );
        assert!(ws.record(attachment).unwrap().deleted_at.is_none());
        assert_eq!(fs::read(&blob).unwrap(), contents);

        if disposition == "move_to_parent" {
            assert_eq!(summary["destination"]["id"], json!(parent));
            assert!(updated.deleted_at.is_none());
            assert_eq!(updated.fields["folder_id"], json!(parent));
            let undo = ws.preview_undo(operation).unwrap();
            ws.apply_undo(
                Uuid::new_v4(),
                operation,
                undo["workspace_revision"].as_i64().unwrap(),
                true,
            )
            .unwrap();
            assert_eq!(
                ws.apply_batch(Uuid::new_v4(), request).unwrap_err().code,
                "PLAN_STALE"
            );
        } else {
            assert_eq!(updated.delete_batch_id, Some(operation));
            let restore = json!({"operations":[{"action":"restore","id":folder,"descendants":true,
                "expect_revision":ws.record(folder).unwrap().revision} ]});
            let preview = ws.preview_batch(restore.clone()).unwrap();
            assert!(
                preview["results"][0]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|record| record["id"] == json!(link.id))
            );
            ws.apply_batch(Uuid::new_v4(), restore).unwrap();
        }
        assert!(ws.record(folder).unwrap().deleted_at.is_none());
        assert!(ws.record(nested).unwrap().deleted_at.is_none());
        let restored = ws.record(link.id).unwrap();
        assert!(restored.deleted_at.is_none());
        assert_eq!(restored.fields["folder_id"], json!(nested));
    }
}

#[test]
fn material_summary_keeps_per_owner_links_and_excludes_unrelated_or_archived_topics() {
    use research_core::{AttachmentAdd, Kind, RecordQuery, dispatch};
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("工作区"), "材料汇总").unwrap();
    let [
        branch,
        branch_section,
        direction,
        other,
        topic,
        cross,
        archived,
        folder,
        reference,
        resource,
    ] = std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","id":branch,"kind":"category","fields":{"title":"普通分类","role":"branch"}},
        {"action":"create","id":direction,"kind":"category","fields":{"title":"本方向","role":"direction","parent_id":branch}},
        {"action":"create","id":other,"kind":"category","fields":{"title":"其他方向","role":"direction"}},
        {"action":"create","id":topic,"kind":"topic","fields":{"title":"直属选题","direction_id":direction}},
        {"action":"create","id":cross,"kind":"topic","fields":{"title":"交叉选题","direction_id":other}},
        {"action":"create","id":archived,"kind":"topic","fields":{"title":"旧选题","direction_id":direction}},
        {"action":"create","id":folder,"kind":"attachment_folder","fields":{"title":"选题附件","owner_id":topic,"owner_type":"topic"}},
        {"action":"create","kind":"relation","fields":{"from_id":cross,"from_type":"topic",
         "to_id":direction,"to_type":"category","relation_type":"secondary_direction"}},
        {"action":"create","id":reference,"kind":"reference","fields":{"title":"汇总文献","type":"article"}},
        {"action":"create","id":resource,"kind":"resource","fields":{"title":"汇总数据集","type":"dataset"}},
        {"action":"create","id":branch_section,"kind":"section","fields":{"owner_id":branch,"owner_type":"category",
          "key":"custom_materials","title":"分类资料"}},
        {"action":"create","kind":"relation","fields":{"from_id":branch_section,"from_type":"section",
          "to_id":reference,"to_type":"reference","relation_type":"reference_link"}}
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
    let input = temp.path().join("共享文件.txt");
    fs::write(&input, b"same data for all owners").unwrap();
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
    let direct = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(direction),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    let asset: Uuid = serde_json::from_value(direct.fields["to_id"].clone()).unwrap();
    let owners = [
        (topic, "topic", Some(folder), "选题材料"),
        (section.id, "section", None, "板块证据"),
        (cross, "topic", None, "交叉方向材料"),
        (archived, "topic", None, "旧材料"),
    ];
    let mut changes: Vec<_> = owners.into_iter().map(|(owner, kind, folder_id, name)| json!({
        "action":"create","kind":"relation","fields":{"from_id":owner,"from_type":kind,"to_id":asset,
        "to_type":"attachment","relation_type":"attachment_link","folder_id":folder_id,"display_name_override":name}
    })).collect();
    changes.extend([
        json!({"action":"create","kind":"relation","fields":{"from_id":topic,"from_type":"topic",
          "to_id":reference,"to_type":"reference","relation_type":"reference_link"}}),
        json!({"action":"create","kind":"relation","fields":{"from_id":section.id,"from_type":"section",
          "to_id":resource,"to_type":"resource","relation_type":"resource_link"}}),
        json!({"action":"archive","id":archived,"archived":true,"expect_revision":ws.record(archived).unwrap().revision}),
    ]);
    ws.apply_batch(Uuid::new_v4(), json!({"operations":changes}))
        .unwrap();
    let start = ws.info().unwrap();
    let summary = |args| dispatch(&ws, "relation materials", args).unwrap();
    let mut request = json!({"owner_id":direction,"to_types":["attachment"],"limit":1});
    let mut rows = Vec::new();
    loop {
        let page = summary(request.clone());
        rows.extend(page["items"].as_array().unwrap().iter().cloned());
        if page["next_cursor"].is_null() {
            break;
        }
        request["cursor"] = page["next_cursor"].clone();
    }
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .all(|row| row["to"]["id"] == json!(asset) && row["availability"] == "available")
    );
    let by_owner = |id| {
        rows.iter()
            .find(|row| row["owner"]["id"] == json!(id))
            .unwrap()
    };
    assert_eq!(
        by_owner(topic)["link"]["fields"]["display_name_override"],
        "选题材料"
    );
    assert_eq!(
        by_owner(topic)["link"]["fields"]["folder_id"],
        json!(folder)
    );
    assert_eq!(
        by_owner(section.id)["owner_path"],
        json!(["本方向", "直属选题", section.title()])
    );
    assert_eq!(by_owner(direction)["link"]["id"], json!(direct.id));
    let archived_summary =
        summary(json!({"owner_id":direction,"to_types":["attachment"],"include_archived":true}));
    let all = archived_summary["items"].as_array().unwrap();
    assert_eq!(all.len(), 4);
    assert!(all.iter().any(|row| row["owner"]["id"] == json!(archived)));
    assert!(!all.iter().any(|row| row["owner"]["id"] == json!(cross)));
    let resources = summary(json!({"owner_id":direction,"to_types":["reference","resource"]}));
    let items = resources["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(
        items
            .iter()
            .any(|row| row["owner"]["id"] == json!(topic) && row["to"]["id"] == json!(reference))
    );
    assert!(
        items.iter().any(
            |row| row["owner"]["id"] == json!(section.id) && row["to"]["id"] == json!(resource)
        )
    );
    let direct_attachment =
        summary(json!({"owner_id":direction,"to_types":["attachment"],"direct_only":true}));
    assert_eq!(
        direct_attachment["workspace_revision"],
        start.workspace_revision
    );
    let direct_rows = direct_attachment["items"].as_array().unwrap();
    assert_eq!(direct_rows.len(), 1);
    assert_eq!(direct_rows[0]["link"]["id"], json!(direct.id));
    assert_eq!(direct_rows[0]["availability"], "available");
    let direct_reference =
        summary(json!({"owner_id":topic,"to_types":["reference"],"direct_only":true}));
    assert_eq!(direct_reference["items"].as_array().unwrap().len(), 1);
    assert_eq!(direct_reference["items"][0]["to"]["id"], json!(reference));
    let section_material =
        summary(json!({"owner_id":section.id,"to_types":["resource"],"direct_only":true}));
    assert_eq!(section_material["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        section_material["items"][0]["owner_path"],
        json!([section.title()])
    );
    assert_eq!(section_material["items"][0]["to"]["id"], json!(resource));
    let branch_materials = summary(json!({"owner_id":branch,"to_types":["reference","resource"]}));
    let items = branch_materials["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["owner"]["id"], json!(branch_section));
    assert_eq!(items[0]["to"]["id"], json!(reference));
    assert_eq!(items[0]["owner_path"], json!(["普通分类", "分类资料"]));
    assert_eq!(ws.info().unwrap(), start);
}

#[cfg(windows)]
#[test]
fn fails_cleanly_when_both_the_markdown_and_workspace_draft_cannot_be_written() {
    use research_core::Draft;
    use std::fs;
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("只读故障验收");
    let workspace = Workspace::create(&path, "保存故障").unwrap();
    let owner = Uuid::new_v4();
    let section = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","kind":"category","id":owner,"fields":{"role":"direction","title":"原始方向"}},
        {"action":"create","kind":"section","id":section,"fields":{"owner_id":owner,"owner_type":"category","key":"overview","title":"概述"},"body":""}
    ]})).unwrap();
    let record = workspace.record(section).unwrap();
    let body_path = path.join(record.body_path.as_deref().unwrap());
    let saved = fs::read(&body_path).unwrap();
    let mut permissions = fs::metadata(&body_path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&body_path, permissions.clone()).unwrap();
    let draft_directory = path.join(".workspace/drafts");
    let parked = path.join(".workspace/drafts-for-test");
    fs::rename(&draft_directory, &parked).unwrap();
    fs::write(&draft_directory, "模拟不可写的草稿目录").unwrap();
    let original_revision = workspace.info().unwrap().workspace_revision;
    let operation = Uuid::new_v4();
    let draft = "中文草稿全文\n保留引号\"和换行";
    let request = json!({"operations":[{"action":"update","id":record.id,"expect_revision":record.revision,
        "expect_body_hash":record.body_hash,"body":draft}]});
    let save = workspace.apply_batch(operation, request.clone());
    let autosave = workspace.save_draft(Draft {
        id: record.id,
        body: draft.to_owned(),
        base_revision: record.revision,
        base_hash: record.body_hash.clone(),
        saved_at: String::new(),
    });
    permissions.set_readonly(false);
    fs::set_permissions(&body_path, permissions).unwrap();
    fs::remove_file(&draft_directory).unwrap();
    fs::rename(&parked, &draft_directory).unwrap();
    assert!(save.is_err());
    assert!(autosave.is_err());
    assert_eq!(fs::read(body_path).unwrap(), saved);
    assert_eq!(
        workspace.info().unwrap().workspace_revision,
        original_revision
    );
    assert!(workspace.operation_status(operation).unwrap().is_none());
    assert!(workspace.draft(record.id).unwrap().is_none());
    workspace.apply_batch(operation, request).unwrap();
    assert_eq!(
        workspace.markdown(record.id).unwrap().body.as_deref(),
        Some(draft)
    );
}
#[test]
fn workspace_search_filters_roles_scope_and_archived_ancestors_and_centers_excerpts() {
    use research_core::{Kind, RecordQuery, SearchQuery, Workspace};
    use serde_json::json;
    use uuid::Uuid;

    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("范围检索"), "范围检索").unwrap();
    let [active, archived, direction, archived_direction, reference] =
        std::array::from_fn(|_| Uuid::new_v4());
    workspace.apply_batch(Uuid::new_v4(),json!({"operations":[
        {"action":"create","kind":"category","id":active,"fields":{"role":"branch","title":"中文对象分类"}},
        {"action":"create","kind":"category","id":archived,"fields":{"role":"branch","title":"旧分支"}},
        {"action":"create","kind":"category","id":direction,"fields":{"role":"direction","title":"中文对象方向","parent_id":active,"content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}},
        {"action":"create","kind":"category","id":archived_direction,"fields":{"role":"direction","title":"中文对象旧方向","parent_id":archived,"content_template_id":common::DIRECTION_TEMPLATE,"content_template_version":1}},
        {"action":"create","kind":"reference","id":reference,"fields":{"type":"article","title":"虚构中文对象文献","year":9876}}
    ]})).unwrap();
    let mut sections = Vec::new();
    for id in [direction, archived_direction] {
        let section = workspace
            .list_records(RecordQuery {
                scope_id: Some(id),
                kind: Some(Kind::Section),
                ..Default::default()
            })
            .unwrap()
            .items
            .remove(0);
        workspace.apply_batch(Uuid::new_v4(),json!({"operations":[{
            "action":"update","id":section.id,"expect_revision":section.revision,
            "expect_body_hash":section.body_hash,"body":format!("{} 雨滴特征 {}", "前".repeat(240), "后".repeat(180))
        }]})).unwrap();
        sections.push(section.id);
    }
    workspace.apply_batch(Uuid::new_v4(),json!({"operations":[{
        "action":"archive","id":archived,"expect_revision":workspace.record(archived).unwrap().revision,"archived":true
    }]})).unwrap();

    let active_hit = workspace
        .search(SearchQuery {
            query: "雨滴特征".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(active_hit.items.len(), 1);
    assert_eq!(active_hit.items[0].record.id, sections[0]);
    assert!(!active_hit.items[0].archived);
    let excerpt = active_hit.items[0].excerpt.as_deref().unwrap();
    assert!(excerpt.starts_with('…') && excerpt.ends_with('…') && excerpt.contains("雨滴特征"));
    assert!(excerpt.chars().count() <= 162);
    let title = workspace.record(sections[0]).unwrap().title().to_owned();
    let metadata_hit = workspace
        .search(SearchQuery {
            query: title,
            scope_id: Some(direction),
            kind: Some(Kind::Section),
            ..Default::default()
        })
        .unwrap();
    let hit = metadata_hit
        .items
        .iter()
        .find(|hit| hit.record.id == sections[0])
        .unwrap();
    assert!(hit.excerpt.is_none());
    let old_hit = workspace
        .search(SearchQuery {
            query: "雨滴".into(),
            scope_id: Some(archived),
            kind: Some(Kind::Section),
            include_archived: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(old_hit.items.len(), 1);
    assert_eq!(old_hit.items[0].record.id, sections[1]);
    assert!(old_hit.items[0].archived);
    assert_eq!(old_hit.items[0].path[0], "旧分支");
    let page = |cursor| {
        workspace
            .search(SearchQuery {
                query: "雨滴".into(),
                limit: Some(1),
                cursor,
                include_archived: true,
                ..Default::default()
            })
            .unwrap()
    };
    let first_page = page(None);
    let second_page = page(first_page.next_cursor);
    assert_eq!(first_page.items.len(), 1);
    assert_eq!(second_page.items.len(), 1);
    assert_ne!(
        first_page.items[0].record.id,
        second_page.items[0].record.id
    );
    assert!(second_page.next_cursor.is_none());
    let directions = workspace
        .search(SearchQuery {
            query: "中文对象".into(),
            role: Some("direction".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(directions.items.len(), 1);
    assert_eq!(directions.items[0].record.id, direction);
    let year = workspace
        .search(SearchQuery {
            query: "9876".into(),
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(year.items[0].record.id, reference);
    let graph_objects = workspace
        .search(SearchQuery {
            query: "中文对象".into(),
            kinds: Some(vec![Kind::Reference, Kind::Resource]),
            limit: Some(1),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(graph_objects.items.len(), 1);
    assert_eq!(graph_objects.items[0].record.id, reference);
    assert!(graph_objects.next_cursor.is_none());
}

#[test]
fn scoped_search_follows_visible_material_links_and_matches_attachment_aliases() {
    use research_core::{AttachmentAdd, Kind, RecordQuery, SearchQuery, Workspace};
    use serde_json::json;
    use uuid::Uuid;

    let temp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(temp.path().join("共享资料检索"), "共享资料检索").unwrap();
    let [
        branch,
        direction,
        other,
        section,
        paper,
        unrelated,
        resource,
    ] = std::array::from_fn(|_| Uuid::new_v4());
    ws.apply_batch(Uuid::new_v4(), json!({"operations":[
        {"action":"create","id":branch,"kind":"category","fields":{"title":"主要分支","role":"branch"}},
        {"action":"create","id":direction,"kind":"category","fields":{"title":"工作方向","role":"direction","parent_id":branch}},
        {"action":"create","id":other,"kind":"category","fields":{"title":"其他方向","role":"direction"}},
        {"action":"create","id":section,"kind":"section","fields":{"title":"文献来源","key":"sources","owner_id":direction,"owner_type":"category"}},
        {"action":"create","id":paper,"kind":"reference","fields":{"title":"毫米波文献","type":"article"}},
        {"action":"create","id":unrelated,"kind":"reference","fields":{"title":"其他毫米波文献","type":"article"}},
        {"action":"create","id":resource,"kind":"resource","fields":{"title":"毫米波数据集","type":"dataset"}},
        {"action":"create","kind":"relation","fields":{"from_id":direction,"from_type":"category","to_id":paper,"to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":section,"from_type":"section","to_id":paper,"to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":other,"from_type":"category","to_id":unrelated,"to_type":"reference","relation_type":"reference_link"}},
        {"action":"create","kind":"relation","fields":{"from_id":section,"from_type":"section","to_id":resource,"to_type":"resource","relation_type":"resource_link"}}
    ]})).unwrap();
    let path = temp.path().join("sample.txt");
    std::fs::write(&path, "synthetic attachment").unwrap();
    ws.add_attachments(
        Uuid::new_v4(),
        AttachmentAdd {
            paths: vec![path],
            owner_id: Some(paper),
            expect_revision: None,
            folder_id: None,
        },
    )
    .unwrap();
    let link = ws
        .list_records(RecordQuery {
            kind: Some(Kind::Relation),
            scope_id: Some(paper),
            ..Default::default()
        })
        .unwrap()
        .items
        .pop()
        .unwrap();
    let attachment: Uuid = serde_json::from_value(link.fields["to_id"].clone()).unwrap();
    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"update","id":link.id,"expect_revision":link.revision,
        "fields":{"display_name_override":"毫米波原始附件"}}]}),
    )
    .unwrap();
    let search = |scope_id, kind, archived| {
        ws.search(SearchQuery {
            query: "毫米波".into(),
            scope_id,
            kind: Some(kind),
            include_archived: archived,
            limit: Some(1),
            ..Default::default()
        })
        .unwrap()
    };
    let references = search(Some(branch), Kind::Reference, false);
    assert_eq!(references.items[0].record.id, paper);
    assert!(references.next_cursor.is_none());
    assert_eq!(
        search(Some(other), Kind::Reference, false).items[0]
            .record
            .id,
        unrelated
    );
    assert_eq!(
        search(Some(branch), Kind::Resource, false).items[0]
            .record
            .id,
        resource
    );
    let files = search(Some(branch), Kind::Attachment, false);
    assert_eq!(files.items[0].record.id, attachment);
    assert_eq!(files.items[0].excerpt.as_deref(), Some("毫米波原始附件"));
    assert!(
        search(Some(other), Kind::Attachment, false)
            .items
            .is_empty()
    );
    assert_eq!(
        search(None, Kind::Attachment, false).items[0].record.id,
        attachment
    );

    ws.apply_batch(
        Uuid::new_v4(),
        json!({"operations":[{"action":"archive","id":branch,
        "expect_revision":ws.record(branch).unwrap().revision,"archived":true}]}),
    )
    .unwrap();
    assert!(
        search(Some(branch), Kind::Reference, false)
            .items
            .is_empty()
    );
    assert!(
        search(Some(branch), Kind::Attachment, false)
            .items
            .is_empty()
    );
    assert_eq!(
        search(Some(branch), Kind::Reference, true).items[0]
            .record
            .id,
        paper
    );
    assert_eq!(
        search(Some(branch), Kind::Attachment, true).items[0]
            .record
            .id,
        attachment
    );
}

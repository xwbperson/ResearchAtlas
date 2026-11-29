use research_core::{BibliographyFormat, Kind, RecordQuery, ReferenceChoice, Workspace, dispatch};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use uuid::Uuid;

fn apply(workspace: &Workspace, file: &Path) -> serde_json::Value {
    let preview = workspace.bibliography_preview(file).unwrap();
    workspace
        .bibliography_import(
            file,
            Uuid::new_v4(),
            preview["plan"].as_str().unwrap().into(),
        )
        .unwrap()
}

#[test]
fn bibliographies_reuse_confirmed_metadata_and_round_trip_selected_records() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "文献交换").unwrap();
    let existing = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{
        "action":"create","kind":"reference","id":existing,
        "fields":{"title":"已核验原始标题","type":"article","doi":"10.1234/EXISTING","verification_status":"verified"}
    }]})).unwrap();
    let bib = temporary.path().join("合成文献.bib");
    let contents = r#"
@string{conference = "离线交换会议"}
@inproceedings{first,
  title = {中文 {Atlas} 测试},
  author = {Garc{\'i}a, Ana and {无线计算研究组}},
  year = {2026},
  crossref = {parent},
  doi = {https://doi.org/10.1234/new},
  url = {https://example.invalid/source},
  abstract = {摘要与检索},
  keywords = {无线, 离线}
}
@proceedings{parent, title = conference, year = {2026}}
@article{existing, title = {不同的外部标题}, doi = {doi:10.1234/existing}}
@article{duplicate, title = {文件内重复}, doi = {10.1234/new}}
"#;
    fs::write(&bib, contents).unwrap();
    let revision = workspace.info().unwrap().workspace_revision;
    let mut choices = BTreeMap::new();
    let mut fingerprint = None::<String>;
    let mut plan = None;
    for _ in 0..5 {
        match workspace.bibliography_preview_with_choices(
            &bib,
            choices.clone(),
            fingerprint.as_deref(),
            (!choices.is_empty()).then_some(revision),
        ) {
            Ok(ready) => {
                plan = Some(ready);
                break;
            }
            Err(error) if error.code == "REFERENCE_REVIEW_REQUIRED" => {
                assert_eq!(error.details["workspace_revision"], revision);
                fingerprint = error.details["source_fingerprint"]
                    .as_str()
                    .map(str::to_owned);
                assert!(fingerprint.is_some());
                for conflict in error.details["conflicts"].as_array().unwrap() {
                    let key = conflict["record_key"].as_str().unwrap().to_owned();
                    let package = conflict["package_candidates"].as_array();
                    let choice = if let Some(candidate) = package.and_then(|rows| rows.first()) {
                        ReferenceChoice::ReusePackage {
                            record_key: candidate["record_key"].as_str().unwrap().to_owned(),
                            keep_incoming_pdfs: true,
                        }
                    } else {
                        ReferenceChoice::Reuse {
                            id: Uuid::parse_str(conflict["candidates"][0]["id"].as_str().unwrap())
                                .unwrap(),
                            keep_incoming_pdfs: true,
                        }
                    };
                    choices.insert(key, choice);
                }
            }
            Err(error) => panic!("unexpected bibliography error: {error:?}"),
        }
    }
    let plan = plan.expect("all bibliography conflicts should be resolved");
    assert!(!choices.is_empty());
    assert_eq!(workspace.info().unwrap().workspace_revision, revision);
    let report = plan["report"]["records"].as_array().unwrap();
    assert_eq!(
        report
            .iter()
            .filter(|row| row["action"] == "create")
            .count(),
        2
    );
    assert_eq!(
        report.iter().filter(|row| row["action"] == "reuse").count(),
        2
    );
    let operation = Uuid::new_v4();
    let token = plan["plan"].as_str().unwrap().to_owned();
    let result = workspace
        .bibliography_import_with_choices(
            &bib,
            operation,
            token.clone(),
            choices.clone(),
            fingerprint.as_deref(),
        )
        .unwrap();
    assert_eq!(
        workspace
            .bibliography_import_with_choices(
                &bib,
                operation,
                token,
                choices,
                fingerprint.as_deref()
            )
            .unwrap(),
        result
    );
    let records = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(records.len(), 3);
    let original = workspace.record(existing).unwrap();
    assert_eq!(original.title(), "已核验原始标题");
    assert_eq!(original.fields["verification_status"], "verified");
    let imported = records
        .iter()
        .find(|row| row.fields.get("doi") == Some(&json!("10.1234/new")))
        .unwrap();
    assert_eq!(imported.title(), "中文 Atlas 测试");
    assert_eq!(imported.fields["year"], 2026);
    assert_eq!(
        imported.fields["authors"],
        json!(["Ana García", "无线计算研究组"])
    );
    assert_eq!(imported.fields["venue"], "离线交换会议");
    assert_eq!(imported.fields["verification_status"], "unverified");
    assert_eq!(imported.fields["keywords"], json!(["无线", "离线"]));
    let revision = workspace.info().unwrap().workspace_revision;
    let replay = apply(&workspace, &bib);
    assert!(
        replay["data"]["report"]["records"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["action"] == "already_applied"),
        "{replay}"
    );
    assert_eq!(workspace.info().unwrap().workspace_revision, revision);

    for (extension, format) in [
        ("bib", BibliographyFormat::Bibtex),
        ("ris", BibliographyFormat::Ris),
    ] {
        let export = temporary.path().join(format!("单条.{extension}"));
        let result = workspace
            .bibliography_export(&export, format, Some(vec![imported.id, imported.id]), false)
            .unwrap();
        assert_eq!(result["records"], 1);
        assert_eq!(
            workspace
                .bibliography_export(&export, format, None, false)
                .unwrap_err()
                .code,
            "OUTPUT_EXISTS"
        );
        let restored =
            Workspace::create(temporary.path().join(format!("还原-{extension}")), "还原").unwrap();
        apply(&restored, &export);
        let rows = restored
            .list_records(RecordQuery {
                kind: Some(Kind::Reference),
                ..Default::default()
            })
            .unwrap()
            .items;
        assert_eq!(rows.len(), 1);
        for field in [
            "title", "authors", "type", "doi", "year", "venue", "url", "abstract", "keywords",
        ] {
            assert_eq!(
                rows[0].fields.get(field),
                imported.fields.get(field),
                "{extension} {field}"
            );
        }
    }
    assert_eq!(workspace.info().unwrap().workspace_revision, revision);
}

#[test]
fn bibliography_conflict_choices_are_bound_to_the_reviewed_source_and_plan() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "文献冲突").unwrap();
    let existing = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{
        "action":"create", "kind":"reference", "id":existing,
        "fields":{"title":"本地标题", "type":"article", "doi":"10.1234/same", "verification_status":"verified"}
    }]})).unwrap();
    let original = workspace.record(existing).unwrap();
    let source = temporary.path().join("冲突.ris");
    let contents = "TY  - JOUR\nTI  - 外部不同标题\nDO  - https://doi.org/10.1234/same\nER  -\n";
    fs::write(&source, contents).unwrap();

    let conflict = dispatch(
        &workspace,
        "reference bibliography-preview",
        json!({"path":source}),
    )
    .unwrap_err();
    assert_eq!(conflict.code, "REFERENCE_REVIEW_REQUIRED");
    let fingerprint = conflict.details["source_fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    let reviewed_revision = conflict.details["workspace_revision"].as_i64().unwrap();
    let row = &conflict.details["conflicts"][0];
    assert_eq!(row["candidates"][0]["id"], json!(existing));
    let choices = json!({row["record_key"].as_str().unwrap(): {
        "action":"reuse", "id":existing, "keep_incoming_pdfs":true
    }});
    assert_eq!(
        dispatch(
            &workspace,
            "reference bibliography-preview",
            json!({
                "path":source, "reference_choices":choices
            })
        )
        .unwrap_err()
        .code,
        "INVALID_INPUT"
    );
    assert_eq!(
        dispatch(
            &workspace,
            "reference bibliography-preview",
            json!({
                "path":source, "reference_choices":choices, "source_fingerprint":fingerprint
            })
        )
        .unwrap_err()
        .code,
        "INVALID_INPUT"
    );
    let preview = dispatch(
        &workspace,
        "reference bibliography-preview",
        json!({
                "path":source, "reference_choices":choices, "source_fingerprint":fingerprint,
                "reviewed_revision":reviewed_revision
        }),
    )
    .unwrap();
    let plan = preview["plan"].as_str().unwrap().to_owned();
    assert_eq!(
        dispatch(
            &workspace,
            "reference bibliography-import",
            json!({
                "path":source, "source_fingerprint":fingerprint, "plan":plan
            })
        )
        .unwrap_err()
        .code,
        "PLAN_STALE"
    );
    fs::write(&source, contents.replace("外部不同标题", "文件已改变")).unwrap();
    assert_eq!(
        dispatch(
            &workspace,
            "reference bibliography-preview",
            json!({
                "path":source, "reference_choices":choices, "source_fingerprint":fingerprint,
                "reviewed_revision":reviewed_revision
            })
        )
        .unwrap_err()
        .code,
        "SOURCE_CHANGED"
    );
    assert_eq!(workspace.record(existing).unwrap(), original);

    fs::write(&source, contents).unwrap();
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"create", "kind":"resource", "id":Uuid::new_v4(),
                "fields":{"title":"其他操作", "type":"dataset"}
            }]}),
        )
        .unwrap();
    assert_eq!(
        dispatch(
            &workspace,
            "reference bibliography-preview",
            json!({
                "path":source, "reference_choices":choices, "source_fingerprint":fingerprint,
                "reviewed_revision":reviewed_revision
            })
        )
        .unwrap_err()
        .code,
        "PLAN_STALE"
    );
    let conflict = dispatch(
        &workspace,
        "reference bibliography-preview",
        json!({"path":source}),
    )
    .unwrap_err();
    let current_revision = conflict.details["workspace_revision"].as_i64().unwrap();
    let renewed = dispatch(
        &workspace,
        "reference bibliography-preview",
        json!({
            "path":source, "reference_choices":choices, "source_fingerprint":fingerprint,
            "reviewed_revision":current_revision
        }),
    )
    .unwrap();
    let plan = renewed["plan"].as_str().unwrap();
    let operation = Uuid::new_v4();
    let payload = json!({"path":source, "reference_choices":choices, "source_fingerprint":fingerprint,
        "plan":plan, "operation_id":operation});
    let imported = dispatch(&workspace, "reference bibliography-import", payload.clone()).unwrap();
    assert_eq!(
        dispatch(&workspace, "reference bibliography-import", payload).unwrap(),
        imported
    );
    assert_eq!(workspace.record(existing).unwrap(), original);
    assert_eq!(workspace.info().unwrap().reference_count, 1);
}

#[test]
fn bibliography_conflicts_can_be_separated_or_skipped() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "选择处理方式").unwrap();
    let [first, second] = std::array::from_fn(|_| Uuid::new_v4());
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[
                {"action":"create", "kind":"reference", "id":first,
                    "fields":{"title":"本地一", "type":"article", "doi":"10.1234/first"}},
                {"action":"create", "kind":"reference", "id":second,
                    "fields":{"title":"本地二", "type":"article", "doi":"10.1234/second"}}
            ]}),
        )
        .unwrap();
    let originals = [
        workspace.record(first).unwrap(),
        workspace.record(second).unwrap(),
    ];
    let source = temporary.path().join("多篇.ris");
    fs::write(
        &source,
        "TY  - JOUR\nTI  - 另建一\nDO  - 10.1234/first\nER  -\n\
        TY  - JOUR\nTI  - 跳过二\nDO  - 10.1234/second\nER  -\n",
    )
    .unwrap();
    let error = dispatch(
        &workspace,
        "reference bibliography-preview",
        json!({"path":source}),
    )
    .unwrap_err();
    assert_eq!(error.code, "REFERENCE_REVIEW_REQUIRED");
    let fingerprint = error.details["source_fingerprint"].as_str().unwrap();
    let revision = error.details["workspace_revision"].as_i64().unwrap();
    let mut choices = serde_json::Map::new();
    for conflict in error.details["conflicts"].as_array().unwrap() {
        let action = match conflict["source"]["title"].as_str().unwrap() {
            "另建一" => "separate",
            "跳过二" => "skip",
            other => panic!("unexpected bibliography row: {other}"),
        };
        choices.insert(
            conflict["record_key"].as_str().unwrap().into(),
            json!({"action":action}),
        );
    }
    assert_eq!(choices.len(), 2);
    let preview = dispatch(
        &workspace,
        "reference bibliography-preview",
        json!({
            "path":source, "source_fingerprint":fingerprint, "reviewed_revision":revision,
            "reference_choices":choices
        }),
    )
    .unwrap();
    dispatch(
        &workspace,
        "reference bibliography-import",
        json!({
            "path":source, "source_fingerprint":fingerprint, "reference_choices":choices,
            "plan":preview["plan"], "operation_id":Uuid::new_v4()
        }),
    )
    .unwrap();
    let records = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items;
    assert_eq!(records.len(), 3);
    assert!(records.iter().any(|record| record.title() == "另建一"));
    assert!(!records.iter().any(|record| record.title() == "跳过二"));
    assert_eq!(workspace.record(first).unwrap(), originals[0]);
    assert_eq!(workspace.record(second).unwrap(), originals[1]);
}

#[test]
fn bibliography_import_reports_url_differences_before_reusing_a_doi() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "书目网址").unwrap();
    let existing = Uuid::new_v4();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{
        "action":"create","kind":"reference","id":existing,"fields":{
            "title":"同一论文","type":"article","doi":"10.1234/same","url":"https://example.invalid/Published"
        }
    }]})).unwrap();
    let original = workspace.record(existing).unwrap();
    let source = temporary.path().join("来源.ris");
    fs::write(&source, "TY  - JOUR\nTI  - 同一论文\nDO  - 10.1234/same\nUR  - https://example.invalid/Preprint\nER  -\n").unwrap();
    let error = dispatch(
        &workspace,
        "reference bibliography-preview",
        json!({"path":source}),
    )
    .unwrap_err();
    assert_eq!(error.code, "REFERENCE_REVIEW_REQUIRED");
    let conflict = &error.details["conflicts"][0];
    assert_eq!(conflict["candidates"][0]["id"], json!(existing));
    assert!(
        conflict["candidates"][0]["differences"]
            .as_array()
            .unwrap()
            .contains(&json!("url"))
    );
    let choices = json!({conflict["record_key"].as_str().unwrap():{
        "action":"reuse","id":existing,"keep_incoming_pdfs":true
    }});
    let fingerprint = &error.details["source_fingerprint"];
    let revision = &error.details["workspace_revision"];
    let preview = dispatch(&workspace, "reference bibliography-preview", json!({
        "path":source,"reference_choices":choices,"source_fingerprint":fingerprint,"reviewed_revision":revision
    })).unwrap();
    dispatch(&workspace, "reference bibliography-import", json!({
        "path":source,"reference_choices":choices,"source_fingerprint":fingerprint,"plan":preview["plan"]
    })).unwrap();
    assert_eq!(workspace.record(existing).unwrap().fields, original.fields);
}

#[test]
fn ris_preview_rejects_modified_or_invalid_input_and_export_respects_archive_scope() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("工作区"), "文献基线").unwrap();
    let source = temporary.path().join("来源.RIS");
    let first = "\u{feff}TY  - BOOK\r\nT1  - 中文书目\r\nA1  - 张三\r\nPY  - 991/07/02\r\nPB  - 合成出版社\r\nSN  - 978-7-000-00001-2\r\nN2  - 摘要首行\r\n    中文续行\r\nER  - \r\n";
    fs::write(&source, first).unwrap();
    let plan = workspace.bibliography_preview(&source).unwrap();
    let before = workspace.info().unwrap();
    fs::write(&source, first.replace("中文书目", "改过标题")).unwrap();
    assert_eq!(
        workspace
            .bibliography_import(
                &source,
                Uuid::new_v4(),
                plan["plan"].as_str().unwrap().to_owned()
            )
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    assert_eq!(workspace.info().unwrap(), before);
    fs::write(&source, "TY  - BOOK\nTI  - 缺少结束行").unwrap();
    assert_eq!(
        workspace.bibliography_preview(&source).unwrap_err().code,
        "INVALID_BIBLIOGRAPHY"
    );
    fs::write(&source, first).unwrap();
    apply(&workspace, &source);
    let record = workspace
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    assert_eq!(record.fields["authors"], json!(["张三"]));
    assert_eq!(record.fields["year"], 991);
    assert_eq!(record.fields["identifiers"]["isbn"], "9787000000012");
    assert_eq!(record.fields["abstract"], "摘要首行\n中文续行");
    workspace
        .apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"archive","id":record.id,"expect_revision":record.revision,"archived":true
            }]}),
        )
        .unwrap();
    let archived = temporary.path().join("归档.ris");
    assert_eq!(
        workspace
            .bibliography_export(&archived, BibliographyFormat::Ris, None, false)
            .unwrap_err()
            .code,
        "INVALID_INPUT"
    );
    assert!(!archived.exists());
    assert_eq!(
        workspace
            .bibliography_export(&archived, BibliographyFormat::Ris, None, true)
            .unwrap()["records"],
        1
    );
    let restored = Workspace::create(temporary.path().join("归档还原"), "归档还原").unwrap();
    apply(&restored, &archived);
    let row = restored
        .list_records(RecordQuery {
            kind: Some(Kind::Reference),
            ..Default::default()
        })
        .unwrap()
        .items
        .remove(0);
    assert_eq!(row.fields["abstract"], record.fields["abstract"]);
    assert_eq!(row.fields["year"], record.fields["year"]);
}

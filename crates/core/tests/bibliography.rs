use research_core::{BibliographyFormat, Kind, RecordQuery, Workspace};
use serde_json::json;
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
    let plan = workspace.bibliography_preview(&bib).unwrap();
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
        .bibliography_import(&bib, operation, token.clone())
        .unwrap();
    assert_eq!(
        workspace
            .bibliography_import(&bib, operation, token)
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

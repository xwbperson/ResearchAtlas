use crate::attachment_usage::markdown_attachments;
use crate::diagnostics::{body_files, history_files, parse_id};
use crate::journal::{FileChanges, digest};
use crate::links::logical_links;
use crate::package::WireRef;
use crate::records::require_record;
use crate::{Draft, Error, Kind, Record, Result, Workspace};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use uuid::Uuid;

#[derive(Serialize)]
pub struct TrashPurgePreview {
    batch_id: Uuid,
    workspace_revision: i64,
    items: Vec<TrashItem>,
    blockers: Vec<TrashBlocker>,
}

#[derive(Serialize)]
struct TrashItem {
    id: Uuid,
    kind: Kind,
    title: String,
    parent: Option<String>,
    deleted_at: Option<String>,
}

#[derive(Serialize)]
struct TrashBlocker {
    reason: &'static str,
    related_id: String,
}

impl Workspace {
    pub fn preview_trash_purge(&self, batch: Uuid) -> Result<TrashPurgePreview> {
        self.read(|db, _| {
            let records = deleted_batch(db, batch)?;
            let mut files = FileChanges::default();
            let blockers = dependencies(self, db, batch, &records, &mut files)?;
            let items = records
                .into_iter()
                .map(|record| {
                    let parent = record
                        .scope_id
                        .or(record.identifier("owner_id")?)
                        .map(|id| require_record(db, id).map(|parent| parent.title().to_owned()))
                        .transpose()?;
                    Ok(TrashItem {
                        id: record.id,
                        kind: record.kind,
                        title: record.title().to_owned(),
                        parent,
                        deleted_at: record.deleted_at,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(TrashPurgePreview {
                batch_id: batch,
                workspace_revision: revision(db)?,
                items,
                blockers,
            })
        })
    }

    pub fn apply_trash_purge(
        &self,
        operation: Uuid,
        batch: Uuid,
        expected_revision: i64,
        confirmation: &str,
    ) -> Result<Value> {
        if confirmation != "永久清理" {
            return Err(Error::new(
                "CONFIRMATION_REQUIRED",
                "请阅读预览并输入“永久清理”",
            ));
        }
        self.write_transaction(
            operation,
            &json!({"trash_purge":batch,"expected_workspace_revision":expected_revision}),
            |db, files| {
                if revision(db)? != expected_revision {
                    return Err(Error::new("PLAN_STALE", "工作区已变化，请重新预览清理范围"));
                }
                let records = deleted_batch(db, batch)?;
                let blockers = dependencies(self, db, batch, &records, files)?;
                if !blockers.is_empty() {
                    return Err(Error::new("TRASH_DEPENDENCY", blockers[0].reason)
                        .with_details(json!({"blockers":blockers})));
                }

                // Only registered files owned by this batch are removed. Asset blobs can be shared.
                for record in &records {
                    if let Some((path, hash)) = record.body_path.as_ref().zip(record.body_hash.as_ref()) {
                        files.remove(path.clone(), hash.clone())?;
                    }
                }
                let batch_key = batch.to_string();
                let batch_filter = "SELECT id FROM records WHERE delete_batch_id = ?1";
                let historical_files = format!(
                    "SELECT before_body_path, json_extract(before_json, '$.body_hash')
                     FROM change_entries WHERE before_body_path IS NOT NULL
                        AND record_id IN ({batch_filter})"
                );
                let mut statement = db.prepare(&historical_files)?;
                for row in statement.query_map([&batch_key], |row| Ok((row.get(0)?, row.get(1)?)))? {
                    let (path, hash) = row?;
                    files.remove(path, hash)?;
                }

                // Keep operation IDs to prevent old requests from recreating purged content.
                // Their former results could contain the deleted titles or full record fields.
                db.execute(
                    &format!("UPDATE committed_operations
                              SET result_json = json_set(result_json, '$.data', json('{{\"purged_history\":true}}'))
                              WHERE operation_id IN (SELECT operation_id FROM change_entries
                                                      WHERE record_id IN ({batch_filter}))"),
                    [&batch_key],
                )?;
                db.execute(
                    &format!("DELETE FROM change_entries WHERE record_id IN ({batch_filter})"),
                    [&batch_key],
                )?;
                db.execute(
                    "INSERT INTO workspace_settings (key,value)
                     SELECT 'retired_record:' || id, 'true' FROM records WHERE delete_batch_id = ?1",
                    [&batch_key],
                )?;
                db.execute("DELETE FROM records WHERE delete_batch_id = ?1", [&batch_key])?;
                Ok((true, json!({"batch_id":batch,"purged_records":records.len()})))
            },
        )
    }
}

fn revision(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT revision FROM workspace_meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?)
}

fn deleted_batch(db: &Connection, batch: Uuid) -> Result<Vec<Record>> {
    let mut statement = db.prepare(
        "SELECT id FROM records WHERE delete_batch_id = ?1 ORDER BY updated_at DESC, id",
    )?;
    let records = statement
        .query_map([batch.to_string()], |row| row.get::<_, String>(0))?
        .map(|row| require_record(db, parse_id(&row?)?))
        .collect::<Result<Vec<_>>>()?;
    if records.is_empty() {
        return Err(Error::new("RECORD_NOT_FOUND", "此批次已没有待清理对象"));
    }
    Ok(records)
}

fn dependencies(
    workspace: &Workspace,
    db: &Connection,
    batch: Uuid,
    records: &[Record],
    files: &mut FileChanges,
) -> Result<Vec<TrashBlocker>> {
    let mut blockers = Vec::new();
    let batch_key = batch.to_string();
    let target =
        "WITH target(id) AS MATERIALIZED (SELECT id FROM records WHERE delete_batch_id = ?1)";
    let checks = [
        (
            "批次外仍有下属对象或关联",
            "SELECT id FROM records WHERE id NOT IN target AND (
                scope_id IN target OR EXISTS (SELECT 1 FROM json_tree(fields) WHERE lower(atom) IN target)
             ) LIMIT 1",
        ),
        (
            "批次外的历史仍引用待清理对象",
            "SELECT record_id FROM change_entries WHERE record_id NOT IN target AND (
                EXISTS (SELECT 1 FROM json_tree(before_json) WHERE lower(atom) IN target)
                OR EXISTS (SELECT 1 FROM json_tree(after_json) WHERE lower(atom) IN target)
             ) LIMIT 1",
        ),
        (
            "曾有同一操作同时修改待清理对象与其他对象",
            "SELECT record_id FROM change_entries
             WHERE record_id NOT IN target
                AND operation_id IN (SELECT operation_id FROM change_entries WHERE record_id IN target)
                AND (before_json IS NULL OR json_remove(before_json, '$.updated_at', '$.revision')
                                       <> json_remove(after_json, '$.updated_at', '$.revision'))
             LIMIT 1",
        ),
        (
            "导入映射仍需保留待清理对象",
            "SELECT package_id FROM import_mappings WHERE target_id IN target LIMIT 1",
        ),
        (
            "调研任务仍引用待清理对象",
            "SELECT task_id FROM research_tasks WHERE
                EXISTS (SELECT 1 FROM json_tree(payload) WHERE lower(atom) IN target)
                OR EXISTS (SELECT 1 FROM json_tree(context) WHERE lower(atom) IN target)
             LIMIT 1",
        ),
    ];
    for (reason, query) in checks {
        if let Some(related_id) = db
            .query_row(&format!("{target} {query}"), params![batch_key], |row| {
                row.get(0)
            })
            .optional()?
        {
            blockers.push(TrashBlocker { reason, related_id });
        }
    }
    for record in records {
        let path = format!(".workspace/drafts/{}.json", record.id);
        if workspace.resolve(&path)?.try_exists()? {
            blockers.push(TrashBlocker {
                reason: "对象仍有未处置的草稿，请先恢复对象并处理草稿",
                related_id: record.id.to_string(),
            });
        } else {
            files.observe(path, None);
        }
    }
    if blockers.is_empty()
        && records
            .iter()
            .any(|record| matches!(record.kind, Kind::Reference | Kind::Attachment))
    {
        let ids: HashSet<_> = records.iter().map(|record| record.id).collect();
        for file in body_files(db)?.into_iter().chain(history_files(db)?) {
            let Some(id) = file.record.filter(|id| !ids.contains(id)) else {
                continue;
            };
            // Read the bytes on disk so an externally edited Markdown file cannot bypass the check.
            let body = fs::read_to_string(workspace.resolve(&file.path)?)?;
            if refers_to(&body, &ids) {
                blockers.push(TrashBlocker {
                    reason: "其他对象的正文或历史正文仍有链接",
                    related_id: id.to_string(),
                });
                break;
            }
            files.observe(file.path, Some(digest(body.as_bytes())));
        }
        if blockers.is_empty() {
            for (id, path) in workspace
                .draft_files()?
                .into_iter()
                .filter(|(id, _)| !ids.contains(id))
            {
                let Some(bytes) = files.read_observed(workspace, &path)? else {
                    continue;
                };
                if refers_to(&Draft::decode(&bytes, id)?.body, &ids) {
                    blockers.push(TrashBlocker {
                        reason: "其他对象的草稿仍有链接",
                        related_id: id.to_string(),
                    });
                    break;
                }
            }
        }
    }
    Ok(blockers)
}

fn refers_to(body: &str, ids: &HashSet<Uuid>) -> bool {
    logical_links(body)
        .iter()
        .any(|link| matches!(link.reference, WireRef::Id { id } if ids.contains(&id)))
        || markdown_attachments(body)
            .iter()
            .any(|(_, id)| id.is_some_and(|id| ids.contains(&id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RecordQuery;

    #[test]
    fn interrupted_purge_recovers_records_and_files_together() {
        for (phase, committed) in [
            ("journal_first_file", false),
            ("after_database_commit", true),
        ] {
            let location = tempfile::tempdir().unwrap();
            let workspace = Workspace::create(location.path().join("workspace"), "回收站").unwrap();
            let direction = Uuid::new_v4();
            workspace.apply_batch(Uuid::new_v4(),json!({"operations":[
                {"action":"create","kind":"category","id":direction,"fields":{"title":"待清理","role":"direction"}},
                {"action":"create","kind":"section","fields":{"owner_id":direction,"owner_type":"category","key":"overview","title":"概述"}}
            ]})).unwrap();
            let section = workspace
                .list_records(RecordQuery {
                    kind: Some(Kind::Section),
                    scope_id: Some(direction),
                    ..Default::default()
                })
                .unwrap()
                .items
                .remove(0);
            workspace
                .apply_batch(
                    Uuid::new_v4(),
                    json!({"operations":[
                        {"action":"update","id":section.id,"expect_revision":section.revision,
                         "expect_body_hash":section.body_hash,"body":"清理事务测试正文"}
                    ]}),
                )
                .unwrap();
            let path = workspace
                .root()
                .join(workspace.record(section.id).unwrap().body_path.unwrap());
            let batch = Uuid::new_v4();
            workspace.apply_batch(batch,json!({"expect_workspace_revision":workspace.info().unwrap().workspace_revision,"operations":[
                {"action":"delete","id":direction,"expect_revision":workspace.record(direction).unwrap().revision,
                 "confirmed":true}
            ]})).unwrap();
            let plan = workspace.preview_trash_purge(batch).unwrap();
            let operation = Uuid::new_v4();
            crate::journal::inject_failure(phase);
            assert_eq!(
                workspace
                    .apply_trash_purge(operation, batch, plan.workspace_revision, "永久清理")
                    .unwrap_err()
                    .code,
                "INJECTED_FAILURE"
            );
            let reopened = Workspace::open(workspace.root()).unwrap();
            assert_eq!(reopened.record(section.id).is_err(), committed);
            assert_eq!(path.exists(), !committed);
            assert_eq!(
                reopened.operation_status(operation).unwrap().is_some(),
                committed
            );
            assert!(reopened.doctor().unwrap().healthy);
            reopened
                .apply_trash_purge(operation, batch, plan.workspace_revision, "永久清理")
                .unwrap();
            assert!(!path.exists());
            assert!(reopened.doctor().unwrap().healthy);
        }
    }
}

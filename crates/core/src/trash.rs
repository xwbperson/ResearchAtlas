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
use std::collections::{HashMap, HashSet};
use std::fs;
use uuid::Uuid;

// Older workspaces may still contain active links or folders owned by a deleted
// object. They are invisible while the owner is in the trash and belong to the
// same permanent cleanup; independently deleted records stay in their own batch.
const PURGE_TARGET: &str = "WITH RECURSIVE target(id) AS (
    SELECT id FROM records WHERE delete_batch_id = ?1
    UNION
    SELECT child.id FROM records child JOIN target parent ON
        (child.kind IN ('relation','reference_evidence') AND child.scope_id=parent.id)
        OR (child.kind='attachment_folder' AND json_extract(child.fields,'$.owner_id')=parent.id)
    WHERE child.deleted_at IS NULL
)";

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
    is_root: bool,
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
            let members: HashSet<_> = records.iter().map(|record| record.id).collect();
            let items = records
                .into_iter()
                .map(|record| {
                    let extra_parent = match record.kind {
                        Kind::AttachmentFolder => record.identifier("owner_id")?,
                        Kind::Relation
                            if record.fields.get("relation_type").and_then(Value::as_str)
                                == Some("attachment_link") =>
                        {
                            record.identifier("folder_id")?
                        }
                        _ => None,
                    };
                    let is_root = !record
                        .scope_id
                        .into_iter()
                        .chain(extra_parent)
                        .any(|id| members.contains(&id));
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
                        is_root,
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

                // Fold legacy hidden dependants into the batch inside the same
                // transaction; they will be removed below, never exposed active.
                db.execute(&format!("{PURGE_TARGET} UPDATE records SET deleted_at=?2, delete_batch_id=?1
                    WHERE id IN target AND deleted_at IS NULL"), params![batch.to_string(), crate::workspace::now()])?;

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

                retain_task_topic_limits(db, &batch_key)?;
                redact_purged_history(db, &batch_key, &records)?;
                db.execute(
                    &format!("DELETE FROM change_entries WHERE record_id IN ({batch_filter})"),
                    [&batch_key],
                )?;
                db.execute(
                    "INSERT INTO workspace_settings (key,value)
                     SELECT 'retired_record:' || id, 'true' FROM records WHERE delete_batch_id = ?1",
                    [&batch_key],
                )?;
                let reference_index_has_owner: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='reference_identifiers')
                         AND EXISTS(SELECT 1 FROM pragma_table_info('reference_identifiers', 'main') WHERE name='record_id')",
                    [], |row| row.get(0),
                )?;
                if reference_index_has_owner {
                    db.execute(&format!("DELETE FROM reference_identifiers WHERE record_id IN ({batch_filter})"), [&batch_key])?;
                }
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

fn retain_task_topic_limits(db: &Connection, batch: &str) -> Result<()> {
    let mut statement = db.prepare(
        "SELECT returns.task_id, count(DISTINCT changes.record_id)
         FROM change_entries changes
         JOIN research_task_returns returns ON returns.operation_id=changes.operation_id
         JOIN records item ON item.id=changes.record_id
         WHERE item.delete_batch_id=?1 AND item.kind='topic' AND changes.before_json IS NULL
         GROUP BY returns.task_id",
    )?;
    let rows = statement
        .query_map([batch], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);
    for (task, count) in rows {
        let key = format!("retired_task_topics:{task}");
        let old: Option<String> = db
            .query_row(
                "SELECT value FROM workspace_settings WHERE key=?1",
                [&key],
                |row| row.get(0),
            )
            .optional()?;
        let previous = old
            .map(|value| serde_json::from_str::<i64>(&value))
            .transpose()
            .map_err(|_| Error::new("WORKSPACE_CORRUPT", "已清理任务选题的计数无效"))?
            .unwrap_or(0);
        let total = previous
            .checked_add(count)
            .filter(|total| *total >= 0)
            .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "已清理任务选题的计数超出范围"))?;
        db.execute(
            "INSERT INTO workspace_settings(key,value) VALUES (?1,?2)
                    ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, total.to_string()],
        )?;
    }
    Ok(())
}

fn redact_purged_history(db: &Connection, batch: &str, records: &[Record]) -> Result<()> {
    let ids: HashSet<String> = records.iter().map(|record| record.id.to_string()).collect();
    let mut keys: HashMap<String, HashSet<String>> = HashMap::new();
    let mut mappings = db.prepare(
        "SELECT package_id,record_key FROM import_mappings
        WHERE target_id IN (SELECT id FROM records WHERE delete_batch_id=?1)",
    )?;
    for row in mappings.query_map([batch], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        let (package, key) = row?;
        keys.entry(package).or_default().insert(key);
    }
    drop(mappings);
    let mut statement = db.prepare(
        "SELECT operation_id,result_json FROM committed_operations operation
         WHERE EXISTS (SELECT 1 FROM change_entries c JOIN records r ON r.id=c.record_id
                       WHERE c.operation_id=operation.operation_id AND r.delete_batch_id=?1)
            OR EXISTS (SELECT 1 FROM import_mappings m JOIN records r ON r.id=m.target_id
                       WHERE m.operation_id=operation.operation_id AND r.delete_batch_id=?1)
            OR (json_type(operation.result_json,'$.data.report.records')='array' AND EXISTS (
                SELECT 1 FROM json_each(operation.result_json,'$.data.report.records') outcome
                JOIN records r ON r.id=json_extract(outcome.value,'$.target.id')
                WHERE r.delete_batch_id=?1
            ))",
    )?;
    let rows = statement
        .query_map([batch], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);
    for (operation, raw) in rows {
        let mut result: Value = serde_json::from_str(&raw)?;
        let data = result
            .get_mut("data")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "历史操作结果缺少数据"))?;
        let package = data
            .get("package_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let is_import = package.is_some()
            && data
                .get("report")
                .and_then(Value::as_object)
                .and_then(|report| report.get("records"))
                .is_some_and(Value::is_array);
        if is_import {
            let package = package.expect("validated package");
            let target_keys = keys.get(&package);
            data.insert("purged_history".into(), json!(true));
            data.insert("package_title".into(), json!("部分记录已永久清理"));
            data.insert("source_name".into(), Value::Null);
            if data
                .get("target_parent_id")
                .and_then(Value::as_str)
                .is_some_and(|id| ids.contains(id))
            {
                data.insert("target_parent_id".into(), Value::Null);
            }
            let report = data
                .get_mut("report")
                .and_then(Value::as_object_mut)
                .expect("validated report");
            if let Some(rows) = report.get_mut("records").and_then(Value::as_array_mut) {
                rows.retain(|row| {
                    let target = row
                        .get("target")
                        .and_then(|target| target.get("id"))
                        .and_then(Value::as_str);
                    let key = row.get("record_key").and_then(Value::as_str);
                    !target.is_some_and(|id| ids.contains(id))
                        && !key
                            .is_some_and(|key| target_keys.is_some_and(|keys| keys.contains(key)))
                });
                let remaining_roots = rows.iter().filter(|row| row["root"] == true).count();
                report.insert("root_count".into(), json!(remaining_roots));
            }
            if let Some(rows) = report
                .get_mut("additional_changes")
                .and_then(Value::as_array_mut)
            {
                rows.retain(|row| {
                    !row.get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| ids.contains(id))
                });
            }
            if let Some(rows) = report
                .get_mut("inferred_links")
                .and_then(Value::as_array_mut)
            {
                rows.retain(|row| {
                    !["id", "from", "to"].iter().any(|key| {
                        row.get(*key)
                            .and_then(Value::as_str)
                            .is_some_and(|id| ids.contains(id))
                    })
                });
            }
            // Omission notes may be arbitrary source text and can contain removed titles.
            report.insert("omitted".into(), json!([]));
            report.remove("review");
        } else {
            result["data"] = json!({"purged_history":true});
        }
        db.execute(
            "UPDATE committed_operations SET result_json=?2 WHERE operation_id=?1",
            params![operation, serde_json::to_string(&result)?],
        )?;
    }
    Ok(())
}

fn deleted_batch(db: &Connection, batch: Uuid) -> Result<Vec<Record>> {
    let mut statement = db.prepare(&format!(
        "{PURGE_TARGET} SELECT records.id FROM records
        JOIN target ON target.id=records.id ORDER BY records.updated_at DESC, records.id"
    ))?;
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
    let target = PURGE_TARGET;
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
                AND operation_id NOT IN (SELECT operation_id FROM committed_operations
                    WHERE json_type(result_json,'$.data.report.records')='array'
                      AND json_type(result_json,'$.data.package_id')='text')
                AND (before_json IS NULL OR json_remove(before_json, '$.updated_at', '$.revision')
                                       <> json_remove(after_json, '$.updated_at', '$.revision'))
             LIMIT 1",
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

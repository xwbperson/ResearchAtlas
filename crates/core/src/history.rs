use crate::batch::{BodyBaseline, Editor, ensure_active};
use crate::diagnostics::{parse_id, records_for_doctor};
use crate::domain::ensure_structure;
use crate::journal::{Bytes, FileChanges, current_hash, digest};
use crate::records::require_record;
use crate::{Error, Kind, Record, Result, Workspace};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use uuid::Uuid;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
    pub record_id: Option<Uuid>,
    pub before_operation: Option<Uuid>,
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize)]
pub(crate) struct HistoryEntry {
    pub(crate) before: Option<Record>,
    pub(crate) after: Record,
    pub(crate) before_body_path: Option<String>,
}

pub(crate) struct RecordedChange {
    pub(crate) operation_id: Uuid,
    pub(crate) committed_at: String,
    pub(crate) operation_source: Option<String>,
    pub(crate) entry: HistoryEntry,
}

impl Workspace {
    pub fn history(&self, query: HistoryQuery) -> Result<Value> {
        self.read(|db,_|{
            let limit=query.limit.unwrap_or(50).clamp(1,500);
            let cursor=query.before_operation.map(|id| id.to_string());
            let record_id=query.record_id.map(|id|id.to_string());
            let mut statement=db.prepare(
                "SELECT op.operation_id,op.committed_at,count(entry.record_id),
                        json_extract(op.result_json,'$.operation_source')
                 FROM committed_operations op JOIN change_entries entry USING(operation_id)
                 WHERE (?1 IS NULL OR entry.record_id=?1)
                   AND (?2 IS NULL OR (op.committed_at,op.operation_id) <
                       (SELECT committed_at,operation_id FROM committed_operations WHERE operation_id=?2))
                 GROUP BY op.operation_id,op.committed_at
                 ORDER BY op.committed_at DESC,op.operation_id DESC LIMIT ?3"
            )?;
            let rows=statement.query_map(params![record_id,cursor,i64::from(limit)+1],|row|
                Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,i64>(2)?,row.get::<_,Option<String>>(3)?)))?;
            let mut rows=rows.collect::<std::result::Result<Vec<_>,_>>()?;
            let next=if rows.len()>limit as usize {rows.pop();rows.last().map(|row|row.0.clone())} else {None};
            let mut items=Vec::new();
            for (id,at,count,source) in rows {
                items.push(json!({"operation_id":id,"committed_at":at,"records_changed":count,"operation_source":source}));
            }
            let mut repairs=Vec::new();
            if query.record_id.is_none() {
                let mut audit=db.prepare("SELECT recovery_id,operation_id,repaired_at FROM recovery_audit ORDER BY repaired_at DESC LIMIT ?1")?;
                for row in audit.query_map([limit],|row| Ok((row.get::<_,String>(0)?,row.get::<_,Option<String>>(1)?,row.get::<_,String>(2)?)))? {
                    let (id,original,at)=row?;
                    repairs.push(json!({"recovery_id":id,"original_operation_id":original,"repaired_at":at}));
                }
            }
            Ok(json!({"items":items,"next_cursor":next,"repairs":repairs}))
        })
    }

    pub fn history_entry(&self, id: Uuid) -> Result<Value> {
        self.read(|db,_|{
            let summary:Option<(String,String)>=db.query_row("SELECT committed_at,result_json FROM committed_operations WHERE operation_id=?1",
                [id.to_string()],|row|Ok((row.get(0)?,row.get(1)?))).optional()?;
            let (time,result)=summary.ok_or_else(||Error::new("RECORD_NOT_FOUND","找不到历史操作"))?;
            let result = serde_json::from_str::<Value>(&result)?;
            Ok(json!({"operation_id":id,"committed_at":time,"operation_source":result.get("operation_source"),
                "result":result,"entries":history_records(db,id)?}))
        })
    }

    pub fn historical_body(&self, operation: Uuid, record: Uuid) -> Result<Value> {
        self.read(|db, _| {
            let entry = history_record(db, operation, record)?;
            let body = self.read_historical_body(&entry)?;
            let source: Option<String> = db.query_row(
                "SELECT json_extract(result_json,'$.operation_source') FROM committed_operations WHERE operation_id=?1",
                [operation.to_string()], |row| row.get(0),
            )?;
            Ok(json!({"operation_id":operation,"record_id":record,"operation_source":source,"body":body,"entry":entry}))
        })
    }

    pub fn historical_body_by_hash(&self, record: Uuid, hash: &str) -> Result<Option<String>> {
        if !crate::domain::valid_hash(hash) {
            return Err(Error::new("INVALID_INPUT", "须提供规范的 SHA-256 正文散列"));
        }
        self.read(|db, _| {
            let path: Option<String> = db
                .query_row(
                    "SELECT before_body_path FROM change_entries
                 WHERE record_id=?1 AND before_body_path IS NOT NULL
                   AND json_extract(before_json,'$.body_hash')=?2
                 ORDER BY operation_id LIMIT 1",
                    params![record.to_string(), hash],
                    |row| row.get(0),
                )
                .optional()?;
            path.map(|path| self.read_verified_history_text(&path, hash))
                .transpose()
        })
    }

    fn read_historical_body(&self, entry: &HistoryEntry) -> Result<Option<String>> {
        let Some((path, hash)) = entry
            .before_body_path
            .as_ref()
            .zip(entry.before.as_ref().and_then(|old| old.body_hash.as_ref()))
        else {
            return Ok(None);
        };
        self.read_verified_history_text(path, hash).map(Some)
    }

    fn read_verified_history_text(&self, path: &str, hash: &str) -> Result<String> {
        let bytes = fs::read(self.resolve(path)?)?;
        if digest(&bytes) != hash {
            return Err(Error::new("HISTORY_MISMATCH", "历史正文与原记录散列不一致"));
        }
        String::from_utf8(bytes).map_err(|_| Error::new("INVALID_UTF8", "历史正文不可解码"))
    }

    pub(crate) fn restore_historical_body(
        &self,
        operation: Uuid,
        batch: Uuid,
        record: Uuid,
        expected: Option<String>,
    ) -> Result<Value> {
        if expected
            .as_ref()
            .is_some_and(|hash| !crate::domain::valid_hash(hash))
        {
            return Err(Error::new("INVALID_INPUT", "须提供规范的 SHA-256 正文散列"));
        }
        self.write_transaction(
            operation,
            &json!({"restore_body_from":batch,"record_id":record,"expect_body_hash":expected}),
            |db, files| {
                let current = require_record(db, record)?;
                ensure_active(&current)?;
                if !matches!(current.kind, Kind::Section | Kind::Resource | Kind::Prompt)
                    || current.source == "builtin"
                {
                    return Err(Error::new("INVALID_INPUT", "该对象不支持恢复历史正文"));
                }
                let entry = history_record(db, batch, record)?;
                let body = self
                    .read_historical_body(&entry)?
                    .ok_or_else(|| Error::new("HISTORY_MISMATCH", "此历史记录没有可恢复的正文"))?;
                let restored_hash = digest(body.as_bytes());
                if current.body_hash.as_deref() == Some(&restored_hash)
                    && let Some(path) = &current.body_path
                {
                    let actual = current_hash(&self.resolve(path)?)?;
                    if actual == current.body_hash {
                        files.observe(path.clone(), actual);
                        return Ok((false, json!({"record":current})));
                    }
                }
                let mut editor = Editor::new(self, db, files, operation, "manual");
                let saved =
                    editor.restore_markdown(current, body, BodyBaseline::Provided(expected))?;
                let changes = editor.finish()?;
                Ok((
                    !changes.is_empty(),
                    json!({"record":saved, "history_operation_id":batch}),
                ))
            },
        )
    }

    pub fn preview_undo(&self, batch: Uuid) -> Result<Value> {
        self.read(|db,manifest|{
            let mut clone=Connection::open_in_memory()?;
            crate::backup::copy_sqlite_snapshot(db, &mut clone, |_, _| Ok(()))?;
            let current:i64=db.query_row("SELECT revision FROM workspace_meta WHERE singleton=1",[],|row|row.get(0))?;
            let simulation=clone.transaction()?;
            let mut files=FileChanges::default();
            let mut editor=Editor::new(self,&simulation,&mut files,Uuid::new_v4(),"undo");
            revert(&mut editor,batch)?;
            let changes=editor.finish()?;
            Ok(json!({"workspace_id":manifest.workspace_id,"workspace_revision":current,"batch_id":batch,"changes":changes}))
        })
    }

    pub fn apply_undo(
        &self,
        operation: Uuid,
        batch: Uuid,
        revision: i64,
        confirmed: bool,
    ) -> Result<Value> {
        if !confirmed {
            return Err(Error::new(
                "CONFIRMATION_REQUIRED",
                "撤销前请预览并确认受影响内容",
            ));
        }
        self.write_transaction(
            operation,
            &json!({"undo_batch":batch,"expected_workspace_revision":revision}),
            |db, files| {
                let current: i64 = db.query_row(
                    "SELECT revision FROM workspace_meta WHERE singleton=1",
                    [],
                    |row| row.get(0),
                )?;
                if revision != current {
                    return Err(Error::new("PLAN_STALE", "工作区已在预览后发生变化"));
                }
                let mut editor = Editor::new(self, db, files, operation, "undo");
                revert(&mut editor, batch)?;
                let changes = editor.finish()?;
                Ok((true, json!({"reverted_batch":batch,"changes":changes})))
            },
        )
    }
}

fn history_record(db: &Connection, operation: Uuid, record: Uuid) -> Result<HistoryEntry> {
    let mut statement = db.prepare_cached("SELECT before_json,after_json,before_body_path FROM change_entries WHERE operation_id=?1 AND record_id=?2")?;
    let (before, after, body): (Option<String>, String, Option<String>) = statement
        .query_row(params![operation.to_string(), record.to_string()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?
        .ok_or_else(|| Error::new("RECORD_NOT_FOUND", "该对象不在此操作批次"))?;
    decode_entry(before, &after, body)
}

fn history_records(db: &Connection, id: Uuid) -> Result<Vec<HistoryEntry>> {
    let mut statement=db.prepare_cached("SELECT before_json,after_json,before_body_path FROM change_entries WHERE operation_id=?1 ORDER BY record_id")?;
    let rows = statement.query_map([id.to_string()], |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, String>(1)?,
            row.get(2)?,
        ))
    })?;
    rows.map(|row| {
        let (before, after, body) = row?;
        decode_entry(before, &after, body)
    })
    .collect()
}

pub(crate) fn record_changes(db: &Connection, record: Uuid) -> Result<Vec<RecordedChange>> {
    let mut statement = db.prepare_cached(
        "SELECT op.operation_id,op.committed_at,entry.before_json,entry.after_json,entry.before_body_path,
                json_extract(op.result_json,'$.operation_source')
         FROM change_entries entry JOIN committed_operations op USING(operation_id)
         WHERE entry.record_id=?1 ORDER BY op.committed_at,op.operation_id",
    )?;
    let rows = statement.query_map([record.to_string()], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<String>>(5)?,
        ))
    })?;
    rows.map(|row| {
        let (operation, committed_at, before, after, body, operation_source) = row?;
        Ok(RecordedChange {
            operation_id: parse_id(&operation)?,
            committed_at,
            operation_source,
            entry: decode_entry(before, &after, body)?,
        })
    })
    .collect()
}

pub(crate) fn reversal_receipt(db: &Connection, batch: Uuid) -> Result<Option<(String, String)>> {
    // An import can bump an ancestor's revision without changing fields.
    // The undo may have no change entry for that ancestor.
    Ok(db
        .query_row(
            "SELECT undo.operation_id, undo.committed_at
         FROM change_entries candidate JOIN committed_operations undo USING(operation_id)
         WHERE candidate.record_id IN (SELECT record_id FROM change_entries WHERE operation_id=?1)
           AND json_extract(undo.result_json, '$.data.reverted_batch') = ?1
         LIMIT 1",
            [batch.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

fn decode_entry(before: Option<String>, after: &str, body: Option<String>) -> Result<HistoryEntry> {
    Ok(HistoryEntry {
        before: before.as_deref().map(serde_json::from_str).transpose()?,
        after: serde_json::from_str(after)?,
        before_body_path: body,
    })
}

fn revert(editor: &mut Editor<'_>, batch: Uuid) -> Result<()> {
    if editor.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM committed_operations WHERE operation_id = ?1
                                  AND json_extract(result_json, '$.data.purged_history') = 1)",
        [batch.to_string()],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(Error::new(
            "NO_UNDO_RECORDS",
            "回收站永久清理后，此批次不可撤销",
        ));
    }
    if let Some((operation_id, committed_at)) = reversal_receipt(editor.db, batch)? {
        return Err(Error::new("BATCH_ALREADY_REVERTED", "此批次已执行撤销")
            .with_details(json!({"operation_id":operation_id,"committed_at":committed_at})));
    }
    let mut entries = history_records(editor.db, batch)?;
    let adopted_body: Option<String> = editor.db.query_row(
        "SELECT json_extract(result_json, '$.data.adopted_body') FROM committed_operations WHERE operation_id=?1",
        [batch.to_string()], |row| row.get(0),
    ).optional()?.flatten();
    let adopted_body = adopted_body.as_deref().map(parse_id).transpose()?;
    if entries.is_empty() {
        return Err(Error::new(
            "NO_UNDO_RECORDS",
            "此批次没有可撤销的科研对象变更",
        ));
    }
    let affected = entries
        .iter()
        .map(|entry| entry.after.id)
        .collect::<HashSet<_>>();
    let created = entries
        .iter()
        .filter(|entry| entry.before.is_none())
        .map(|entry| entry.after.id)
        .collect::<HashSet<_>>();
    let mut current_bodies = Vec::new();
    for entry in &entries {
        let current = require_record(editor.db, entry.after.id)?;
        if current.revision != entry.after.revision {
            return Err(Error::new("UNDO_CONFLICT","对象在此批次后还有改动")
                .with_details(json!({"id":current.id,"batch_revision":entry.after.revision,"current_revision":current.revision})));
        }
        if let Some(path) = &current.body_path {
            let actual = current_hash(&editor.workspace.resolve(path)?)?;
            if actual != current.body_hash {
                return Err(Error::new(
                    "BODY_CONFLICT",
                    format!("「{}」的正文在磁盘上已变化或缺失，不能撤销此批次。", current.title()),
                ).with_details(json!({"id":current.id,"path":path,"expected":current.body_hash,"actual":actual})));
            }
            current_bodies.push((path.clone(), actual));
        }
    }
    if !created.is_empty() {
        let task: Option<(String, String, String)> = editor.db.query_row(
            "SELECT task.task_id, json_extract(task.payload, '$.target.title'), baseline.key
             FROM research_tasks AS task, json_each(task.payload, '$.baseline') AS baseline
             WHERE task.status='open'
               AND baseline.key IN (SELECT record_id FROM change_entries WHERE operation_id=?1 AND before_json IS NULL)
             ORDER BY task.task_id, baseline.key LIMIT 1",
            [batch.to_string()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?;
        if let Some((task_id, title, record_id)) = task {
            return Err(Error::new(
                "UNDO_CONFLICT",
                format!("「{title}」的开放调研任务仍使用此批次新增的对象。请先关闭或取消该任务。"),
            )
            .with_details(json!({"task_id":task_id,"record_id":record_id})));
        }
        for (_, record) in records_for_doctor(editor.db)? {
            if affected.contains(&record.id) || record.deleted_at.is_some() {
                continue;
            }
            let structural = record.scope_id.is_some_and(|id| created.contains(&id));
            let mut dependent = structural;
            for field in [
                "owner_id",
                "from_id",
                "to_id",
                "folder_id",
                "supersedes_id",
                "current_evaluation_id",
            ] {
                dependent |= record
                    .identifier(field)?
                    .is_some_and(|id| created.contains(&id));
            }
            if let Some(scores) = record.fields.get("scores").and_then(Value::as_array) {
                for score in scores {
                    for id in score
                        .get("evidence_reference_ids")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let Some(id) = id.as_str() {
                            dependent |= created.contains(&parse_id(id)?);
                        }
                    }
                }
            }
            if dependent {
                return Err(Error::new("UNDO_CONFLICT", "此批次新增的对象已有后续依赖")
                    .with_details(json!({"dependent":record.id})));
            }
        }
    }
    // Free the names of newly created records before restoring earlier rows.
    entries.sort_by_key(|entry| entry.before.is_some());
    for entry in entries {
        let mut current = require_record(editor.db, entry.after.id)?;
        if let Some(mut before) = entry.before {
            if before.kind == Kind::Attachment
                && before.fields.get("sha256") != current.fields.get("sha256")
            {
                let asset =
                    crate::assets::info_for_attachment(editor.workspace, editor.db, &before)?;
                if asset.availability != "available" {
                    return Err(Error::new("UNDO_CONFLICT", "旧版本附件字节当前不可用"));
                }
                editor
                    .files
                    .observe(asset.relative_path, Some(asset.sha256));
            }
            if before.body_hash != current.body_hash {
                let path = current
                    .body_path
                    .as_ref()
                    .or(before.body_path.as_ref())
                    .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "正文修订缺少路径"))?;
                let actual = current_hash(&editor.workspace.resolve(path)?)?;
                if actual != current.body_hash {
                    return Err(crate::journal::conflict(path, &current.body_hash, &actual));
                }
                match before.body_hash.as_ref() {
                    Some(hash) => {
                        let source = entry.before_body_path.as_ref().ok_or_else(|| {
                            Error::new("UNDO_CONFLICT", "旧版本正文未经过应用保存")
                        })?;
                        let file = editor.workspace.resolve(source)?;
                        if current_hash(&file)?.as_ref() != Some(hash) {
                            return Err(Error::new("HISTORY_MISMATCH", "旧正文散列与记录不一致"));
                        }
                        editor.files.replace(
                            path.clone(),
                            actual,
                            hash.clone(),
                            Bytes::File(file),
                        )?;
                    }
                    None => {
                        if Some(current.id) != adopted_body
                            && let Some(actual) = actual
                        {
                            editor.files.remove(path.clone(), actual)?;
                        }
                    }
                }
            }
            if before.deleted_at.is_some() != current.deleted_at.is_some()
                && before.trashed_topic_body_path().is_some()
                && before.body_hash.is_some()
                && current.body_path.is_some()
            {
                // The recovered bytes are staged at the current path before the lifecycle move.
                before.body_path.clone_from(&current.body_path);
            }
            before.revision = current.revision;
            before.updated_at = current.updated_at;
            editor.save(before, false)?;
        } else {
            current.deleted_at = Some(editor.timestamp.clone());
            current.delete_batch_id = Some(editor.operation);
            editor.save(current, false)?;
        }
    }
    for id in affected {
        let mut record = require_record(editor.db, id)?;
        if record.deleted_at.is_some() {
            continue;
        }
        if record.kind == Kind::Relation {
            let endpoints = [record.identifier("from_id")?, record.identifier("to_id")?];
            let mut hidden = false;
            for id in endpoints.into_iter().flatten() {
                hidden |= require_record(editor.db, id)?.deleted_at.is_some();
            }
            if hidden {
                continue;
            }
        }
        ensure_structure(editor.db, &mut record).map_err(|error| {
            Error::new("UNDO_CONFLICT", "恢复后的父级、关联或模板条件不再成立")
                .with_details(json!({"id":id,"cause":error}))
        })?;
    }
    // The journal validates files it will replace or move. Observe the remaining
    // files through commit so an external save cannot slip past the preview check.
    for (path, hash) in current_bodies {
        editor.files.observe_unmodified(path, hash);
    }
    Ok(())
}

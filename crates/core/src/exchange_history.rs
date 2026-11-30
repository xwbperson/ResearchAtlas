use crate::history::reversal_receipt;
use crate::queries::RecordLocation;
use crate::records::record_by_id;
use crate::workspace::now;
use crate::{Result, Workspace};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use uuid::Uuid;

const IMPORTS: &str = "json_type(result_json, '$.data.report.records') = 'array'
                       AND json_type(result_json, '$.data.package_id') = 'text'";
const IMPORT_DETAIL_PAGE: u32 = 50;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportHistoryQuery {
    pub before_operation: Option<Uuid>,
    pub limit: Option<u32>,
}

impl Workspace {
    pub fn import_history(&self, query: ImportHistoryQuery) -> Result<Value> {
        self.read(|db, _| {
            let limit = query.limit.unwrap_or(30).clamp(1, 100);
            let sql = format!(
                "SELECT op.operation_id, op.committed_at, json_extract(op.result_json, '$.workspace_revision'),
                        json_extract(op.result_json, '$.data.package_id'),
                        json_extract(op.result_json, '$.data.package_title'),
                        json_extract(op.result_json, '$.data.source_name'),
                        json_extract(op.result_json, '$.data.target_parent_id'),
                        json_extract(op.result_json, '$.data.mounted_at_root'),
                        json_extract(op.result_json, '$.data.report.intent'),
                        (SELECT task_id FROM research_task_returns WHERE operation_id = op.operation_id),
                        coalesce(json_extract(op.result_json, '$.data.purged_history'), 0)
                 FROM committed_operations op WHERE {IMPORTS}
                   AND (?1 IS NULL OR (op.committed_at, op.operation_id) <
                       (SELECT committed_at, operation_id FROM committed_operations WHERE operation_id = ?1))
                 ORDER BY op.committed_at DESC, op.operation_id DESC LIMIT ?2"
            );
            let mut statement = db.prepare(&sql)?;
            let items = statement
                .query_map(params![query.before_operation.map(|id| id.to_string()), limit + 1], |row| {
                    Ok(json!({
                        "operation_id": row.get::<_, String>(0)?,
                        "committed_at": row.get::<_, String>(1)?,
                        "workspace_revision": row.get::<_, i64>(2)?,
                        "package_id": row.get::<_, String>(3)?,
                        "package_title": row.get::<_, Option<String>>(4)?,
                        "source_name": row.get::<_, Option<String>>(5)?,
                        "target_parent_id": row.get::<_, Option<String>>(6)?,
                        "mounted_at_root": row.get::<_, Option<bool>>(7)?,
                        "intent": row.get::<_, String>(8)?,
                        "task_id": row.get::<_, Option<String>>(9)?,
                        "purged_history": row.get::<_, bool>(10)?,
                    }))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(page(items, limit as usize, "operation_id"))
        })
    }

    pub fn import_history_details(&self, operation: Uuid, offset: u32) -> Result<Value> {
        self.import_history_detail_page(operation, offset, false)
    }

    pub(crate) fn import_history_detail_page(
        &self,
        operation: Uuid,
        offset: u32,
        roots_only: bool,
    ) -> Result<Value> {
        self.read(|db, _| {
            let key = operation.to_string();
            let sql = format!(
                "SELECT json_array_length(result_json, '$.data.report.records'),
                        json_extract(result_json, '$.changed'),
                        coalesce(json_extract(result_json, '$.data.purged_history'), 0),
                        json_extract(result_json, '$.data.target_parent_id'),
                        coalesce(json_extract(result_json, '$.data.report.root_count'), 0)
                 FROM committed_operations WHERE operation_id=?1 AND {IMPORTS}"
            );
            let (total, changed, purged, parent, root_count): (u32, bool, bool, Option<String>, u32) = db
                .query_row(&sql, [&key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)))
                .optional()?
                .ok_or_else(|| crate::Error::new("RECORD_NOT_FOUND", "找不到已提交的导入批次"))?;
            let mut statement = db.prepare(
                "SELECT outcome.value FROM committed_operations op,
                         json_each(op.result_json, '$.data.report.records') outcome
                 WHERE op.operation_id=?1 AND (NOT ?2 OR json_extract(outcome.value, '$.root')=1)
                 ORDER BY outcome.key LIMIT ?3 OFFSET ?4",
            )?;
            let items = statement
                .query_map(params![key, roots_only, IMPORT_DETAIL_PAGE, offset], |row| row.get::<_, String>(0))?
                .map(|row| Ok(serde_json::from_str::<Value>(&row?)?))
                .collect::<Result<Vec<_>>>()?;
            let mut targets = BTreeMap::new();
            for id in items.iter().filter_map(|row| row["target"]["id"].as_str()).chain(parent.as_deref()) {
                if targets.contains_key(id) { continue; }
                let id = crate::diagnostics::parse_id(id)?;
                if let Some(record) = record_by_id(db, id)? {
                    let location = RecordLocation::new(db, record)?;
                    targets.insert(id.to_string(), json!({
                        "title":location.record.title(), "path":location.path,
                        "archived":location.archived, "deleted":location.record.deleted_at.is_some(),
                    }));
                }
            }
            let reverted = if changed && !purged {
                reversal_receipt(db, operation)?.map(|(id, at)| json!({"operation_id":id,"committed_at":at}))
            } else { None };
            let next = offset.saturating_add(items.len() as u32);
            let matched_total = if roots_only {root_count} else {total};
            Ok(json!({
                "items":items,"total":total,"changed":changed,"purged_history":purged,
                "root_count":root_count,"roots_only":roots_only,"matched_total":matched_total,
                "targets":targets, "reverted":reverted,
                "offset":offset, "page_size":IMPORT_DETAIL_PAGE,
                "next_offset": (next < matched_total).then_some(next)
            }))
        })
    }
}

// Export receipts are local app data. The source workspace can remain read-only.
pub struct ExportHistory {
    path: PathBuf,
}

impl ExportHistory {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn record(&self, workspace: Uuid, result: &Value) -> Result<()> {
        let (Some(path), Some(format)) = (result["path"].as_str(), result["format"].as_str())
        else {
            return Err(crate::Error::new("INVALID_INPUT", "导出结果缺少路径或格式"));
        };
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let db = Connection::open(&self.path)?;
        db.busy_timeout(Duration::from_secs(3))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS export_receipts (
                id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL, exported_at TEXT NOT NULL,
                format TEXT NOT NULL, path TEXT NOT NULL, records INTEGER, package_id TEXT
             ) STRICT;
             CREATE INDEX IF NOT EXISTS export_receipts_by_workspace
               ON export_receipts(workspace_id, exported_at DESC, id DESC);",
        )?;
        db.execute(
            "INSERT INTO export_receipts VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                Uuid::new_v4().to_string(),
                workspace.to_string(),
                now(),
                format,
                path,
                result["records"]
                    .as_i64()
                    .or_else(|| result["preview"]["records"].as_i64()),
                result["package_id"].as_str(),
            ],
        )?;
        Ok(())
    }

    pub fn list(&self, workspace: Uuid, before: Option<Uuid>, limit: Option<u32>) -> Result<Value> {
        let empty = || json!({"items":[],"next_cursor":null});
        if !self.path.try_exists()? {
            return Ok(empty());
        }
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(3))?;
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='export_receipts')",
            [], |row| row.get::<_, bool>(0),
        )? {
            return Ok(empty());
        }
        let limit = limit.unwrap_or(30).clamp(1, 100);
        let mut statement = db.prepare(
            "SELECT id, exported_at, format, path, records, package_id FROM export_receipts
             WHERE workspace_id=?1 AND (?2 IS NULL OR (exported_at,id) <
                 (SELECT exported_at,id FROM export_receipts WHERE workspace_id=?1 AND id=?2))
             ORDER BY exported_at DESC,id DESC LIMIT ?3",
        )?;
        let items = statement
            .query_map(
                params![
                    workspace.to_string(),
                    before.map(|id| id.to_string()),
                    limit + 1
                ],
                |row| {
                    Ok(json!({
                        "id": row.get::<_, String>(0)?,
                        "exported_at": row.get::<_, String>(1)?,
                        "format": row.get::<_, String>(2)?,
                        "path": row.get::<_, String>(3)?,
                        "records": row.get::<_, Option<i64>>(4)?,
                        "package_id": row.get::<_, Option<String>>(5)?,
                    }))
                },
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(page(items, limit as usize, "id"))
    }
}

fn page(mut items: Vec<Value>, limit: usize, id: &str) -> Value {
    let cursor = if items.len() > limit {
        items.pop();
        items.last().and_then(|row| row[id].as_str())
    } else {
        None
    };
    json!({"items":items,"next_cursor":cursor})
}

use crate::assets::{AssetInfo, inspect_asset};
use crate::domain::valid_hash;
use crate::package::available_space;
use crate::{Error, Result, Workspace};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ReclaimFile {
    sha256: String,
    path: String,
    size_bytes: u64,
    revision: i64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReclaimPlan {
    workspace_id: Uuid,
    workspace_revision: i64,
    files: Vec<ReclaimFile>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReclaimRequest {
    operation_id: Option<Uuid>,
    plan: ReclaimPlan,
    selected: Vec<String>,
    confirmation: String,
}

#[derive(Serialize)]
struct ReclaimIssue {
    sha256: String,
    path: String,
    message: String,
}

#[derive(Default)]
struct Scan {
    files: Vec<ReclaimFile>,
    retained: usize,
    issues: Vec<ReclaimIssue>,
}

impl Workspace {
    pub(crate) fn preview_asset_reclaim(&self) -> Result<Value> {
        self.read(|db, manifest| {
            let result = scan(self, db, None)?;
            let bytes = total(&result.files)?;
            let plan = ReclaimPlan {
                workspace_id:manifest.workspace_id, workspace_revision:revision(db)?, files:result.files,
            };
            Ok(json!({"plan":plan,"reclaimable_bytes":bytes,"retained_assets":result.retained,"issues":result.issues}))
        })
    }

    pub(crate) fn reclaim_assets(&self, request: ReclaimRequest) -> Result<Value> {
        if request.confirmation != "释放空间" {
            return Err(Error::new(
                "CONFIRMATION_REQUIRED",
                "请核对清理预览并输入“释放空间”",
            ));
        }
        let selected: HashSet<_> = request.selected.iter().map(String::as_str).collect();
        let expected: Vec<_> = request
            .plan
            .files
            .iter()
            .filter(|file| selected.contains(file.sha256.as_str()))
            .collect();
        if selected.is_empty()
            || selected.len() != request.selected.len()
            || selected.len() != expected.len()
            || !selected.iter().all(|hash| valid_hash(hash))
        {
            return Err(Error::new("INVALID_INPUT", "请选择预览中可清理的附件文件"));
        }
        let operation = request.operation_id.unwrap_or_else(Uuid::new_v4);
        self.write_transaction(operation, &json!({"asset_reclaim":request}), |db, changes| {
            let workspace_id: String = db.query_row("SELECT workspace_id FROM workspace_meta WHERE singleton=1", [], |row|row.get(0))?;
            if request.plan.workspace_id.to_string()!=workspace_id || request.plan.workspace_revision!=revision(db)? {
                return Err(stale());
            }
            let checked=scan(self,db,Some(&selected))?;
            if checked.files.iter().collect::<Vec<_>>()!=expected {
                return Err(stale());
            }
            let bytes=total(&checked.files)?;
            available_space(&self.resolve(".workspace/staging")?,bytes).map_err(|error| {
                if error.code=="STORAGE_FULL" {
                    Error::new("STORAGE_FULL", "暂存恢复副本的空间不足，请分批清理或先释放磁盘空间")
                        .with_details(json!({"required_bytes":bytes}))
                } else {error}
            })?;
            let mut released=Vec::with_capacity(checked.files.len());
            for file in &checked.files {
                changes.remove(file.path.clone(),file.sha256.clone())?;
                // Keep the former asset audit with the reclamation receipt after retiring its live row.
                let transitions=asset_transitions(db,&file.sha256)?;
                db.execute("DELETE FROM asset_history WHERE sha256=?1",[&file.sha256])?;
                db.execute("DELETE FROM asset_blobs WHERE sha256=?1",[&file.sha256])?;
                released.push(json!({"file":file,"previous_transitions":transitions}));
            }
            Ok((true,json!({"reclaimed_files":released.len(),"reclaimed_bytes":bytes,"files":released})))
        })
    }
}

fn scan(workspace: &Workspace, db: &Connection, selected: Option<&HashSet<&str>>) -> Result<Scan> {
    let mut rows=db.prepare_cached(
        "WITH dependencies(sha256) AS MATERIALIZED (
            SELECT json_extract(fields,'$.sha256') FROM records WHERE kind='attachment'
            UNION SELECT json_extract(before_json,'$.fields.sha256') FROM change_entries
                   WHERE json_extract(before_json,'$.kind')='attachment'
            UNION SELECT json_extract(after_json,'$.fields.sha256') FROM change_entries
                   WHERE json_extract(after_json,'$.kind')='attachment'
         )
         SELECT blob.sha256, blob.path, blob.size_bytes, blob.availability, blob.revision, deps.sha256 IS NOT NULL
         FROM asset_blobs blob LEFT JOIN dependencies deps ON deps.sha256=blob.sha256
         WHERE blob.availability<>'pending' ORDER BY blob.sha256",
    )?;
    let mut report = Scan::default();
    for row in rows.query_map([], |row| {
        Ok((
            AssetInfo {
                sha256: row.get(0)?,
                relative_path: row.get(1)?,
                size_bytes: row.get(2)?,
                availability: row.get(3)?,
                revision: row.get(4)?,
            },
            row.get::<_, bool>(5)?,
        ))
    })? {
        let (asset, used) = row?;
        if selected.is_some_and(|selected| !selected.contains(asset.sha256.as_str())) {
            continue;
        }
        if used {
            report.retained += 1;
            continue;
        }
        match inspect_asset(workspace, asset.clone()) {
            Ok(verified) if verified.availability == "available" => {
                report.files.push(ReclaimFile {
                    sha256: verified.sha256,
                    path: verified.relative_path,
                    size_bytes: verified.size_bytes as u64,
                    revision: verified.revision,
                })
            }
            outcome => report.issues.push(ReclaimIssue {
                sha256: asset.sha256,
                path: asset.relative_path,
                message: outcome.err().map_or_else(
                    || "文件缺失或散列不符，请通过工作区诊断处理".into(),
                    |error| error.message,
                ),
            }),
        }
    }
    Ok(report)
}

fn asset_transitions(db: &Connection, hash: &str) -> Result<Vec<Value>> {
    let mut rows=db.prepare_cached(
        "SELECT operation_id,before_state,after_state FROM asset_history WHERE sha256=?1 ORDER BY operation_id",
    )?;
    let values=rows.query_map([hash],|row|Ok(json!({
        "operation_id":row.get::<_,String>(0)?,"before_state":row.get::<_,Option<String>>(1)?,"after_state":row.get::<_,String>(2)?,
    })))?.collect::<std::result::Result<_,_>>()?;
    Ok(values)
}

fn total(files: &[ReclaimFile]) -> Result<u64> {
    files.iter().try_fold(0u64, |sum, file| {
        sum.checked_add(file.size_bytes)
            .ok_or_else(|| Error::new("FILE_TOO_LARGE", "拟清理字节数超出统计范围"))
    })
}

fn revision(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT revision FROM workspace_meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?)
}

fn stale() -> Error {
    Error::new("PLAN_STALE", "清理范围已变化，请重新预览")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::{asset_by_hash, asset_path, register_asset};
    use crate::batch::Editor;
    use crate::journal::{digest, inject_failure};
    use std::fs;

    #[test]
    fn reclaim_recovers_bytes_and_asset_metadata_on_both_sides_of_commit() {
        for (phase, committed) in [
            ("journal_first_file", false),
            ("after_database_commit", true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let ws = Workspace::create(root.path().join("工作区"), "回收事务").unwrap();
            let bytes = b"orphaned bytes";
            let hash = digest(bytes);
            let source = root.path().join("input.txt");
            fs::write(&source, bytes).unwrap();
            let operation = Uuid::new_v4();
            ws.write_transaction(
                operation,
                &json!({"register_test_asset":hash}),
                |db, files| {
                    let mut editor = Editor::new(&ws, db, files, operation, "manual");
                    register_asset(&mut editor, &hash, bytes.len() as u64, Some(&source))?;
                    Ok((true, json!(null)))
                },
            )
            .unwrap();
            let path = ws.resolve(&asset_path(&hash).unwrap()).unwrap();
            let preview = ws.preview_asset_reclaim().unwrap();
            let request = json!({"plan":preview["plan"],"selected":[hash],"confirmation":"释放空间","operation_id":Uuid::new_v4()});
            inject_failure(phase);
            assert_eq!(
                ws.reclaim_assets(serde_json::from_value(request.clone()).unwrap())
                    .unwrap_err()
                    .code,
                "INJECTED_FAILURE"
            );
            let reopened = Workspace::open(ws.root()).unwrap();
            assert_eq!(
                reopened
                    .read(|db, _| asset_by_hash(db, &hash))
                    .unwrap()
                    .is_none(),
                committed
            );
            if committed {
                assert!(!path.exists());
            } else {
                assert_eq!(fs::read(&path).unwrap(), bytes);
            }
            let receipt = reopened
                .reclaim_assets(serde_json::from_value(request).unwrap())
                .unwrap();
            assert_eq!(receipt["data"]["reclaimed_files"], 1);
            assert_eq!(
                receipt["data"]["files"][0]["previous_transitions"][0]["operation_id"],
                json!(operation)
            );
            assert!(!path.exists());
            assert!(reopened.doctor().unwrap().healthy);
        }
    }
}

use crate::assets::{
    AssetInfo, asset_by_hash, file_state, filename, info_for_attachment, inspect_asset,
    register_asset,
};
use crate::attachment_usage::{AttachmentUsage, scan};
use crate::batch::Editor;
use crate::domain::{ensure_structure, validate_fields};
use crate::journal::FileChanges;
use crate::records::require_record;
use crate::{Error, Record, Result, Workspace};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct IncomingVersion {
    name: String,
    sha256: String,
    size_bytes: u64,
    extension: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct VersionPlan {
    workspace_id: Uuid,
    workspace_revision: i64,
    attachment_id: Uuid,
    attachment_revision: i64,
    usage_token: String,
    current_sha256: String,
    incoming: IncomingVersion,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VersionRequest {
    path: PathBuf,
    plan: VersionPlan,
    #[serde(default)]
    confirmed: bool,
    operation_id: Option<Uuid>,
}

struct VersionReview {
    plan: VersionPlan,
    usage: AttachmentUsage,
    current: AssetInfo,
}

impl Workspace {
    pub(crate) fn preview_attachment_version(&self, id: Uuid, path: &Path) -> Result<Value> {
        self.read(|db, _| {
            let attachment=require_record(db,id)?;
            let review=inspect(self,db,&mut FileChanges::default(),&attachment,path)?;
            if review.plan.incoming.sha256 == review.plan.current_sha256 {
                return Err(Error::new("ATTACHMENT_UNCHANGED", "所选文件的内容与当前版本相同"));
            }
            Ok(json!({"plan":review.plan,"current":review.current,
                "current_name":attachment.fields.get("original_name"),"attachment_usage":review.usage}))
        })
    }

    pub(crate) fn apply_attachment_version(&self, request: VersionRequest) -> Result<Value> {
        if !request.confirmed {
            return Err(Error::new(
                "CONFIRMATION_REQUIRED",
                "请预览引用范围并确认导入新版本",
            ));
        }
        let operation = request.operation_id.unwrap_or_else(Uuid::new_v4);
        self.write_transaction(
            operation,
            &json!({"attachment_version":request}),
            |db, files| {
                let (workspace_id, revision) = identity(db)?;
                if (workspace_id, revision)
                    != (request.plan.workspace_id, request.plan.workspace_revision)
                {
                    return Err(stale());
                }
                let mut attachment = require_record(db, request.plan.attachment_id)?;
                let review = inspect(self, db, files, &attachment, &request.path)?;
                if review.plan != request.plan
                    || review.plan.incoming.sha256 == review.plan.current_sha256
                {
                    return Err(stale());
                }
                let old = review.plan.current_sha256;
                let next = review.plan.incoming;
                let mut editor = Editor::new(self, db, files, operation, "manual");
                register_asset(
                    &mut editor,
                    &next.sha256,
                    next.size_bytes,
                    Some(&request.path),
                )?;
                attachment
                    .fields
                    .insert("sha256".into(), json!(next.sha256));
                attachment
                    .fields
                    .insert("size_bytes".into(), json!(next.size_bytes));
                attachment
                    .fields
                    .insert("original_name".into(), json!(next.name));
                attachment
                    .fields
                    .insert("extension".into(), json!(next.extension));
                attachment.fields.remove("mime_type");
                validate_fields(attachment.kind, &attachment.fields)?;
                ensure_structure(db, &mut attachment)?;
                let saved = editor.save(attachment, false)?;
                let changes = editor.finish()?;
                Ok((
                    true,
                    json!({"record":saved,"previous_sha256":old,"changes":changes}),
                ))
            },
        )
    }
}

fn inspect(
    workspace: &Workspace,
    db: &Connection,
    files: &mut FileChanges,
    record: &Record,
    path: &Path,
) -> Result<VersionReview> {
    let current = info_for_attachment(workspace, db, record)?;
    if current.availability != "available" {
        return Err(Error::new(
            "ASSET_UNAVAILABLE",
            "请先补齐或修复当前附件字节",
        ));
    }
    files.observe(current.relative_path.clone(), Some(current.sha256.clone()));
    let (sha256, size_bytes) =
        file_state(path)?.ok_or_else(|| Error::new("FILE_MISSING", "找不到所选的新版本文件"))?;
    if let Some(known) = asset_by_hash(db, &sha256)? {
        if known.size_bytes as u64 != size_bytes {
            return Err(Error::new(
                "ASSET_CONFLICT",
                "新版本与已有资产登记的大小不一致",
            ));
        }
        let checked = inspect_asset(workspace, known)?;
        if checked.availability == "fault" {
            return Err(Error::new("ASSET_FAULT", "新版本对应的共享资产需要先修复"));
        }
        if checked.availability == "available" {
            files.observe(checked.relative_path, Some(checked.sha256));
        }
    }
    let incoming = IncomingVersion {
        name: filename(path)?.to_owned(),
        sha256,
        size_bytes,
        extension: path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_lowercase),
    };
    let usage = scan(workspace, db, files, record)?;
    let (workspace_id, workspace_revision) = identity(db)?;
    let plan = VersionPlan {
        workspace_id,
        workspace_revision,
        attachment_id: record.id,
        attachment_revision: record.revision,
        usage_token: usage.token(db)?,
        current_sha256: current.sha256.clone(),
        incoming,
    };
    Ok(VersionReview {
        plan,
        usage,
        current,
    })
}

fn identity(db: &Connection) -> Result<(Uuid, i64)> {
    let (workspace_id, revision) = db.query_row(
        "SELECT workspace_id,revision FROM workspace_meta WHERE singleton=1",
        [],
        |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
    )?;
    Ok((crate::diagnostics::parse_id(&workspace_id)?, revision))
}

fn stale() -> Error {
    Error::new("PLAN_STALE", "附件、新版本文件或引用范围已变化，请重新预览")
}

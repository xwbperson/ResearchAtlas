use crate::diagnostics::{body_files, parse_id};
use crate::journal::{FileChanges, digest};
use crate::queries::path_titles;
use crate::records::{record_by_id, require_record, required_id};
use crate::{Draft, Error, Kind, Record, Result, Workspace};
use pulldown_cmark::{Event, Options, Parser, Tag};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Serialize)]
pub(crate) struct AttachmentUsage {
    attachment_id: Uuid,
    attachment_revision: i64,
    structured: Vec<StructuredUse>,
    markdown: Vec<MarkdownUse>,
    warnings: Vec<UsageWarning>,
}

#[derive(Serialize)]
struct UsageOwner {
    id: Uuid,
    path: Vec<String>,
    archived: bool,
    in_trash: bool,
}

#[derive(Serialize)]
struct StructuredUse {
    id: Uuid,
    owner: UsageOwner,
    name: String,
    in_trash: bool,
}

#[derive(Serialize)]
struct MarkdownUse {
    owner: UsageOwner,
    path: String,
    draft: bool,
    lines: Vec<usize>,
}

#[derive(Serialize)]
struct UsageWarning {
    path: String,
    line: Option<usize>,
    message: String,
}

impl AttachmentUsage {
    pub(crate) fn token(&self, db: &Connection) -> Result<String> {
        let workspace_id: String = db.query_row(
            "SELECT workspace_id FROM workspace_meta WHERE singleton=1",
            [],
            |row| row.get(0),
        )?;
        Ok(digest(&serde_json::to_vec(&(workspace_id, self))?))
    }
}

impl Workspace {
    pub(crate) fn attachment_references(&self, id: Uuid) -> Result<Value> {
        self.read(|db, _| {
            let record = require_record(db, id)?;
            let usage = scan(self, db, &mut FileChanges::default(), &record)?;
            let revision: i64 = db.query_row(
                "SELECT revision FROM workspace_meta WHERE singleton=1", [], |row| row.get(0),
            )?;
            Ok(json!({"workspace_revision":revision,"attachment_usage_token":usage.token(db)?,"attachment_usage":usage}))
        })
    }
}

pub(crate) fn scan(
    workspace: &Workspace,
    db: &Connection,
    files: &mut FileChanges,
    record: &Record,
) -> Result<AttachmentUsage> {
    if record.kind != Kind::Attachment || record.deleted_at.is_some() {
        return Err(Error::new("INVALID_INPUT", "请选择未删除的附件"));
    }
    let mut report = AttachmentUsage {
        attachment_id: record.id,
        attachment_revision: record.revision,
        structured: Vec::new(),
        markdown: Vec::new(),
        warnings: Vec::new(),
    };
    let mut links = db.prepare_cached(
        "SELECT id FROM records WHERE kind='relation' AND json_extract(fields,'$.to_id')=?1
         AND json_extract(fields,'$.relation_type')='attachment_link' ORDER BY id",
    )?;
    for link in links.query_map([record.id.to_string()], |row| row.get::<_, String>(0))? {
        let link = require_record(db, parse_id(&link?)?)?;
        let owner = require_record(db, required_id(&link.fields, "from_id")?)?;
        let name = link
            .fields
            .get("display_name_override")
            .and_then(Value::as_str)
            .unwrap_or_else(|| record.title());
        report.structured.push(StructuredUse {
            id: link.id,
            owner: usage_owner(db, &owner)?,
            name: name.to_owned(),
            in_trash: link.deleted_at.is_some(),
        });
    }

    let mut documents: Vec<_> = body_files(db)?
        .into_iter()
        .filter_map(|file| file.record.map(|id| (id, file.path, false)))
        .collect();
    documents.extend(
        workspace
            .draft_files()?
            .into_iter()
            .map(|(id, path)| (id, path, true)),
    );
    documents.sort_unstable();
    let mut live = HashMap::new();
    for (id, path, draft) in documents {
        let body = files.read_observed(workspace, &path).and_then(|data| {
            let data =
                data.ok_or_else(|| Error::new("FILE_MISSING", "找不到已登记的正文或草稿"))?;
            if draft {
                Ok(Draft::decode(&data, id)?.body)
            } else {
                String::from_utf8(data)
                    .map_err(|_| Error::new("INVALID_UTF8", "正文不是有效的 UTF-8"))
            }
        });
        let body = match body {
            Ok(body) => body,
            Err(error) => {
                report.warnings.push(UsageWarning {
                    path,
                    line: None,
                    message: error.message,
                });
                continue;
            }
        };
        let mut lines = Vec::new();
        for (line, destination) in markdown_attachments(&body) {
            if destination == Some(record.id) {
                lines.push(line);
            } else {
                let resolved = if let Some(id) = destination {
                    if let Some(active) = live.get(&id) {
                        *active
                    } else {
                        let active = record_by_id(db, id)?.is_some_and(|target| {
                            target.kind == Kind::Attachment && target.deleted_at.is_none()
                        });
                        live.insert(id, active);
                        active
                    }
                } else {
                    false
                };
                if !resolved {
                    report.warnings.push(UsageWarning {
                        path: path.clone(),
                        line: Some(line),
                        message: destination.map_or_else(
                            || "附件链接缺少有效 ID".into(),
                            |id| format!("附件链接无法定位到有效记录 · {id}"),
                        ),
                    });
                }
            }
        }
        if !lines.is_empty() {
            let owner = require_record(db, id)?;
            report.markdown.push(MarkdownUse {
                owner: usage_owner(db, &owner)?,
                path,
                draft,
                lines,
            });
        }
    }
    Ok(report)
}

fn usage_owner(db: &Connection, record: &Record) -> Result<UsageOwner> {
    Ok(UsageOwner {
        id: record.id,
        path: path_titles(db, record)?,
        archived: record.archived_at.is_some(),
        in_trash: record.deleted_at.is_some(),
    })
}

pub(crate) fn markdown_attachments(body: &str) -> Vec<(usize, Option<Uuid>)> {
    const SCHEME: &[u8] = b"attachment:";
    if !body.contains([':', '&']) {
        return Vec::new();
    }
    let body = body.trim_start_matches('\u{feff}');
    let newlines: Vec<_> = body.match_indices('\n').map(|(index, _)| index).collect();
    Parser::new_ext(body, Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            let Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) = event
            else {
                return None;
            };
            if !dest_url
                .as_bytes()
                .get(..SCHEME.len())?
                .eq_ignore_ascii_case(SCHEME)
            {
                return None;
            }
            let id = &dest_url[SCHEME.len()..];
            let id = (id.len() == 36).then(|| Uuid::parse_str(id).ok()).flatten();
            Some((
                1 + newlines.partition_point(|index| *index < range.start),
                id,
            ))
        })
        .collect()
}

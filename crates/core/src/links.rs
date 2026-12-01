use crate::batch::{Editor, NewRecord, into_fields};
use crate::journal::derived_uuid;
use crate::package::WireRef;
use crate::records::{find_identity, record_by_id, require_record};
use crate::{Error, Kind, Record, Result, Workspace};
use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use uuid::Uuid;

pub(crate) struct LogicalLink {
    pub(crate) kind: Kind,
    pub(crate) reference: WireRef,
    pub(crate) destination: Option<Range<usize>>,
    pub(crate) autolink: bool,
}

pub(crate) const MARKDOWN_OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_MATH);

pub(crate) fn unsupported_destination() -> Error {
    Error::new(
        "UNSUPPORTED_MARKDOWN_LINK",
        "无法改写正文中的文献或附件链接，请用未转义的 ref: 或 attachment: 直接书写链接地址后重试",
    )
}

fn logical_destination(value: &str) -> Option<(Kind, WireRef)> {
    let bytes = value.as_bytes();
    let (kind, scheme) = if bytes
        .get(..11)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"attachment:"))
    {
        (Kind::Attachment, 11)
    } else if bytes.get(..4)?.eq_ignore_ascii_case(b"ref:") {
        (Kind::Reference, 4)
    } else {
        return None;
    };
    let token = &value[scheme..];
    let reference = if let Some(local) = token.strip_prefix("local/") {
        if local.is_empty()
            || local.len() > 160
            || !local
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return None;
        }
        WireRef::Local {
            local: local.into(),
        }
    } else {
        WireRef::Id {
            id: Uuid::parse_str(token).ok()?,
        }
    };
    Some((kind, reference))
}

fn borrowed_range(body: &str, text: &CowStr<'_>) -> Option<Range<usize>> {
    let CowStr::Borrowed(text) = text else {
        return None;
    };
    let start = (text.as_ptr() as usize).checked_sub(body.as_ptr() as usize)?;
    let end = start.checked_add(text.len())?;
    (body.get(start..end) == Some(*text)).then_some(start..end)
}

// Use the same Markdown interpretation for dependency mapping, saved relations,
// reports and cleanup. Reference definitions may be used more than once, but
// their source destination must only be rewritten once, in source order.
pub(crate) fn logical_links(body: &str) -> Vec<LogicalLink> {
    if !body.contains([':', '&']) {
        return Vec::new();
    }
    let parser = Parser::new_ext(body, MARKDOWN_OPTIONS);
    let mut located = BTreeMap::new();
    let mut unlocated = Vec::new();
    for event in parser {
        let Event::Start(
            Tag::Link {
                link_type,
                dest_url,
                ..
            }
            | Tag::Image {
                link_type,
                dest_url,
                ..
            },
        ) = event
        else {
            continue;
        };
        let Some((kind, reference)) = logical_destination(&dest_url) else {
            continue;
        };
        // The parser borrows plain destinations from the source. Escapes can
        // produce an owned URL with no exact source position for rewriting.
        let destination = borrowed_range(body, &dest_url);
        let link = LogicalLink {
            kind,
            reference,
            destination: destination.clone(),
            autolink: link_type == LinkType::Autolink,
        };
        if let Some(range) = destination {
            located.entry((range.start, range.end)).or_insert(link);
        } else {
            unlocated.push(link);
        }
    }
    located.into_values().chain(unlocated).collect()
}

pub(crate) fn connect(
    editor: &mut Editor<'_>,
    owner: Uuid,
    kind: Kind,
    target: Uuid,
) -> Result<Option<Record>> {
    let from = require_record(editor.db, owner)?;
    let to = require_record(editor.db, target)?;
    if to.kind != kind {
        return Err(Error::new(
            "INVALID_RELATION",
            "正文逻辑链接的目标类型与协议不符",
        ));
    }
    let relation = if kind == Kind::Attachment {
        "attachment_link"
    } else {
        "reference_link"
    };
    if find_identity(
        editor.db,
        Kind::Relation,
        Some(owner),
        &format!("{relation}:{target}"),
    )?
    .is_some()
    {
        return Ok(None);
    }
    let id = derived_uuid(&[
        b"markdown-link",
        owner.as_bytes(),
        target.as_bytes(),
        relation.as_bytes(),
    ]);
    let id = if record_by_id(editor.db, id)?.is_some() {
        Uuid::new_v4()
    } else {
        id
    };
    editor.create(NewRecord {
        kind:Kind::Relation,id,instantiate:false,body:None,
        fields:into_fields(json!({"relation_type":relation,"from_id":owner,"from_type":from.kind,"to_id":target,"to_type":kind}))?,
    }).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReferenceLinkSelection {
    owner_id: Uuid,
    reference_ids: BTreeSet<Uuid>,
    operation_id: Option<Uuid>,
}

pub(crate) fn link_references(workspace: &Workspace, payload: Value) -> Result<Value> {
    let input: ReferenceLinkSelection = crate::commands::decode(payload)?;
    if input.reference_ids.is_empty() {
        return Err(Error::new("INVALID_INPUT", "请至少选择一篇文献"));
    }
    let operation = input.operation_id.unwrap_or_else(Uuid::new_v4);
    let request = json!({"operation":"link_references","owner_id":input.owner_id,"reference_ids":input.reference_ids});
    workspace.write_transaction(operation, &request, |db, files| {
        let owner = require_record(db, input.owner_id)?;
        if !matches!(owner.kind, Kind::Category | Kind::Topic | Kind::Section)
            || owner.deleted_at.is_some()
            || crate::queries::RecordLocation::new(db, owner.clone())?.archived
        {
            return Err(Error::new(
                "INVALID_PARENT",
                "所选对象已归档或不可用，请重新选择",
            ));
        }
        let mut editor = Editor::new(workspace, db, files, operation, "manual");
        let mut created = Vec::new();
        let mut existing = Vec::new();
        let mut archived_links = Vec::new();
        let mut archived_references = Vec::new();
        let mut unavailable = Vec::new();
        for reference in input.reference_ids {
            let Some(record) = record_by_id(db, reference)?
                .filter(|record| record.kind == Kind::Reference && record.deleted_at.is_none())
            else {
                unavailable.push(reference);
                continue;
            };
            if record.archived_at.is_some() {
                archived_references.push(reference);
                continue;
            }
            if let Some(link) = find_identity(
                db,
                Kind::Relation,
                Some(owner.id),
                &format!("reference_link:{reference}"),
            )? {
                if link.archived_at.is_some() {
                    archived_links.push(reference);
                } else {
                    existing.push(reference);
                }
                continue;
            }
            if let Some(link) = connect(&mut editor, owner.id, Kind::Reference, reference)? {
                created.push(link.id);
            }
        }
        let changes = editor.finish()?;
        Ok((
            !changes.is_empty(),
            json!({
                "created":created,"existing":existing,"archived_links":archived_links,
                "archived_references":archived_references,"unavailable":unavailable,
            }),
        ))
    })
}

pub(crate) fn manual_links(
    editor: &Editor<'_>,
    kind: Kind,
    body: Option<&str>,
) -> Vec<LogicalLink> {
    if editor.source == "manual" && matches!(kind, Kind::Section | Kind::Resource) {
        return body.map(logical_links).unwrap_or_default();
    }
    Vec::new()
}

pub(crate) fn link_registered(
    editor: &mut Editor<'_>,
    owner: Uuid,
    links: Vec<LogicalLink>,
) -> Result<()> {
    for link in links {
        if let WireRef::Id { id } = link.reference {
            connect(editor, owner, link.kind, id)?;
        } else {
            return Err(Error::new(
                "INVALID_RELATION",
                "外部包内的逻辑链接需要先通过数据包导入",
            ));
        }
    }
    Ok(())
}

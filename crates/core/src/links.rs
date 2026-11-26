use crate::batch::{Editor, NewRecord, into_fields};
use crate::journal::derived_uuid;
use crate::package::WireRef;
use crate::records::{find_identity, record_by_id, require_record};
use crate::{Error, Kind, Record, Result};
use serde_json::json;
use std::ops::Range;
use uuid::Uuid;

pub(crate) struct LogicalLink {
    pub(crate) kind: Kind,
    pub(crate) reference: WireRef,
    pub(crate) token: Range<usize>,
}

// The logical schemes are recognized in Markdown link destinations and autolinks.
pub(crate) fn logical_links(body: &str) -> Vec<LogicalLink> {
    let mut links = Vec::new();
    let mut offset = 0;
    let mut fence = None;
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let marker = trimmed
            .as_bytes()
            .first()
            .copied()
            .filter(|byte| matches!(*byte, b'~' | 96));
        if let Some(marker) = marker {
            let count = trimmed.bytes().take_while(|byte| *byte == marker).count();
            if count >= 3 {
                match fence {
                    Some((start, n)) if start == marker && count >= n => fence = None,
                    None => fence = Some((marker, count)),
                    _ => {}
                }
                offset += line.len();
                continue;
            }
        }
        if fence.is_some() {
            offset += line.len();
            continue;
        }
        let mut inline_code = 0;
        let mut ticks = 0;
        for (at, character) in line.char_indices() {
            if character == '\u{60}' {
                ticks += 1;
                continue;
            }
            if ticks != 0 {
                if inline_code == ticks {
                    inline_code = 0;
                } else if inline_code == 0 {
                    inline_code = ticks;
                }
                ticks = 0;
            }
            if inline_code != 0
                || (character == '(' && !line[..at].ends_with(']'))
                || !matches!(character, '(' | '<')
            {
                continue;
            }
            if line[..at].ends_with('\\') {
                continue;
            }
            let rest = &line[at + 1..];
            let (kind, scheme, token) = if let Some(token) = rest.strip_prefix("attachment:") {
                (Kind::Attachment, "attachment:", token)
            } else if let Some(token) = rest.strip_prefix("ref:") {
                (Kind::Reference, "ref:", token)
            } else {
                continue;
            };
            let length = token
                .bytes()
                .position(|byte| byte.is_ascii_whitespace() || matches!(byte, b')' | b'>'))
                .unwrap_or(token.len());
            let token = &token[..length];
            let reference = if let Some(local) = token.strip_prefix("local/") {
                if local.is_empty()
                    || local.len() > 160
                    || !local
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                {
                    continue;
                }
                WireRef::Local {
                    local: local.into(),
                }
            } else {
                let Ok(id) = Uuid::parse_str(token) else {
                    continue;
                };
                WireRef::Id { id }
            };
            let start = offset + at + 1 + scheme.len();
            links.push(LogicalLink {
                kind,
                reference,
                token: start..start + length,
            });
        }
        offset += line.len();
    }
    links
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

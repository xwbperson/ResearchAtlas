use super::{Graph, ImportRequest};
use crate::records::{normalize, reference_keys, required_string};
use crate::{Error, Fields, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReferenceChoice {
    Reuse { id: Uuid, keep_incoming_pdfs: bool },
    Separate,
    Skip,
}

#[derive(Default)]
pub(super) struct Plan {
    pub(super) references: BTreeMap<String, Option<Uuid>>,
    pub(super) attachments: BTreeMap<String, Uuid>,
    pub(super) skipped: BTreeSet<String>,
}

#[derive(Clone, Serialize)]
struct Pdf {
    name: String,
    sha256: String,
}

struct IncomingPdf {
    relation: String,
    attachment: String,
    file: Pdf,
}

fn text<'a>(fields: &'a Fields, key: &str) -> &'a str {
    fields
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

fn is_pdf(fields: &Fields) -> bool {
    text(fields, "extension").eq_ignore_ascii_case("pdf")
        || text(fields, "mime_type").eq_ignore_ascii_case("application/pdf")
        || ["asset_file", "display_name", "original_name"]
            .iter()
            .any(|key| {
                text(fields, key)
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
            })
}

fn authors(fields: &Fields) -> Vec<String> {
    fields
        .get("authors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(normalize)
        .filter(|name| !name.is_empty())
        .collect()
}

fn reference_url(fields: &Fields) -> Option<&str> {
    let url = text(fields, "url");
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .filter(|rest| !rest.is_empty() && !rest.chars().any(char::is_whitespace))
        .map(|_| url)
}

fn has_metadata(fields: &Fields) -> bool {
    !reference_keys(fields).is_empty()
        || reference_url(fields).is_some()
        || ((!authors(fields).is_empty() || !text(fields, "publisher").is_empty())
            && (fields.get("year").is_some_and(Value::is_i64) || !text(fields, "venue").is_empty()))
}

fn paper_details(fields: &Fields) -> Value {
    let mut details = Fields::new();
    for key in ["title", "doi", "venue", "publisher", "url"] {
        if let Some(value) = fields.get(key).and_then(Value::as_str) {
            details.insert(key.into(), json!(value));
        }
    }
    details.insert(
        "year".into(),
        json!(fields.get("year").and_then(Value::as_i64)),
    );
    let author_names: Vec<_> = fields
        .get("authors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    details.insert("authors".into(), json!(author_names));
    let identifiers: Fields = fields
        .get("identifiers")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, value)| value.is_string())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    details.insert("identifiers".into(), json!(identifiers));
    json!(details)
}

fn different_metadata(source: &Fields, local: &Fields) -> bool {
    let identities = reference_keys(source);
    let other = reference_keys(local);
    identities.iter().any(|key| {
        key.split_once(':').is_some_and(|(scheme, _)| {
            let mut comparable = other
                .iter()
                .filter(|value| {
                    value
                        .split_once(':')
                        .is_some_and(|(kind, _)| kind == scheme)
                })
                .peekable();
            comparable.peek().is_some() && !comparable.any(|value| value == key)
        })
    }) || ["title", "venue", "publisher"].iter().any(|field| {
        let a = text(source, field);
        let b = text(local, field);
        !a.is_empty() && !b.is_empty() && normalize(a) != normalize(b)
    }) || {
        let a = authors(source);
        let b = authors(local);
        !a.is_empty() && !b.is_empty() && a != b
    } || matches!((source.get("year").and_then(Value::as_i64),local.get("year").and_then(Value::as_i64)), (Some(a),Some(b)) if a!=b)
}

#[derive(Default)]
struct LibraryIndex {
    fields: BTreeMap<Uuid, Fields>,
    by_identifier: HashMap<String, BTreeSet<Uuid>>,
    by_title: HashMap<String, BTreeSet<Uuid>>,
    by_url: HashMap<String, BTreeSet<Uuid>>,
    by_hash: HashMap<String, BTreeSet<Uuid>>,
    pdfs: BTreeMap<Uuid, Vec<(Uuid, Pdf)>>,
}

impl LibraryIndex {
    fn load(db: &Connection, include_non_pdf: bool) -> Result<Self> {
        let mut index = Self::default();
        let mut papers = db.prepare(
            "SELECT id, fields FROM records WHERE kind='reference' AND deleted_at IS NULL",
        )?;
        for row in papers.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })? {
            let (id, fields) = row?;
            let id = crate::diagnostics::parse_id(&id)?;
            let fields = serde_json::from_str::<Fields>(&fields)?;
            for key in reference_keys(&fields) {
                index.by_identifier.entry(key).or_default().insert(id);
            }
            index
                .by_title
                .entry(normalize(text(&fields, "title")))
                .or_default()
                .insert(id);
            if let Some(url) = reference_url(&fields) {
                index.by_url.entry(url.to_owned()).or_default().insert(id);
            }
            index.fields.insert(id, fields);
        }
        let mut files = db.prepare(
            "SELECT link.scope_id, attachment.id, attachment.fields
             FROM records link
             JOIN records paper ON paper.id=link.scope_id AND paper.kind='reference' AND paper.deleted_at IS NULL
             JOIN records attachment ON attachment.id=json_extract(link.fields,'$.to_id')
                  AND attachment.kind='attachment' AND attachment.deleted_at IS NULL
             WHERE link.kind='relation' AND link.deleted_at IS NULL
                 AND json_extract(link.fields,'$.relation_type')='attachment_link'
             ORDER BY attachment.id",
        )?;
        for row in files.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })? {
            let (paper, attachment, fields) = row?;
            let fields = serde_json::from_str::<Fields>(&fields)?;
            if include_non_pdf || is_pdf(&fields) {
                let id = crate::diagnostics::parse_id(&paper)?;
                let file = Pdf {
                    name: text(&fields, "display_name").to_owned(),
                    sha256: required_string(&fields, "sha256")?.to_owned(),
                };
                index
                    .by_hash
                    .entry(file.sha256.clone())
                    .or_default()
                    .insert(id);
                index
                    .pdfs
                    .entry(id)
                    .or_default()
                    .push((crate::diagnostics::parse_id(&attachment)?, file));
            }
        }
        Ok(index)
    }

    fn file_list(&self, id: Uuid) -> &[(Uuid, Pdf)] {
        self.pdfs.get(&id).map(Vec::as_slice).unwrap_or_default()
    }
}

pub(super) fn plan(
    db: &Connection,
    graph: &Graph<'_>,
    order: &[usize],
    all_order: &[usize],
    request: &ImportRequest,
    read_only_reuse: bool,
) -> Result<Plan> {
    let package = graph.package;
    let incoming_refs: Vec<_> = order
        .iter()
        .map(|&index| &package.records[index])
        .filter(|row| row.kind == "reference")
        .collect();
    for key in request.reference_choices.keys() {
        if !incoming_refs.iter().any(|row| row.record_key == *key) {
            return Err(Error::new(
                "INVALID_IMPORT_OPTIONS",
                "文献处理选项必须指向当前选题范围内的文献",
            ));
        }
    }
    let mut result = Plan::default();
    if incoming_refs.is_empty() {
        return Ok(result);
    }
    let known = LibraryIndex::load(db, read_only_reuse)?;
    let mut incoming_files: HashMap<&str, Vec<IncomingPdf>> = HashMap::new();
    for &position in order {
        let link = &package.records[position];
        if link.kind != "relation" || text(&link.fields, "relation_type") != "attachment_link" {
            continue;
        }
        let (Some(from), Some(to)) = (link.reference("from")?, link.reference("to")?) else {
            continue;
        };
        let (Some(paper), Some(attachment)) =
            (graph.internal(&from, None)?, graph.internal(&to, None)?)
        else {
            continue;
        };
        let paper = &package.records[paper];
        let attachment = &package.records[attachment];
        if paper.kind != "reference"
            || attachment.kind != "attachment"
            || (!read_only_reuse && !is_pdf(&attachment.fields))
        {
            continue;
        }
        let fields = package.attachment_fields(attachment)?;
        incoming_files
            .entry(paper.record_key.as_str())
            .or_default()
            .push(IncomingPdf {
                relation: link.record_key.clone(),
                attachment: attachment.record_key.clone(),
                file: Pdf {
                    name: text(&fields, "display_name").to_owned(),
                    sha256: required_string(&fields, "sha256")?.to_owned(),
                },
            });
    }
    let already_imported: HashMap<_, _> = db
        .prepare("SELECT record_key,target_id FROM import_mappings WHERE package_id=?1")?
        .query_map([package.manifest.package_id.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut conflicts = Vec::new();
    let mut skipped_papers = BTreeSet::new();
    let mut incoming_identifiers = HashMap::new();
    for row in incoming_refs {
        let source = &row.fields;
        let key = row.record_key.as_str();
        let previous = already_imported
            .get(key)
            .map(|value| crate::diagnostics::parse_id(value))
            .transpose()?;
        if let Some(id) = previous
            && !known.fields.contains_key(&id)
        {
            return Err(Error::new("IMPORT_CONFLICT", "已导入的文献记录不可用")
                .with_details(json!({"record_key":key,"id":id})));
        }
        let files = incoming_files
            .get(key)
            .into_iter()
            .flatten()
            .filter(|file| !already_imported.contains_key(&file.relation))
            .collect::<Vec<_>>();
        let renamed = request.rename.contains_key(key);
        if renamed && (request.topics_only || request.reference_choices.contains_key(key)) {
            return Err(Error::new(
                "INVALID_IMPORT_OPTIONS",
                "请选择文献冲突中的处理方式",
            ));
        }
        let title = required_string(source, "title")?;
        let identifiable = files.is_empty() || has_metadata(source);
        if renamed && !identifiable {
            return Err(Error::new(
                "REFERENCE_METADATA_REQUIRED",
                "带 PDF 的文献需要题名及可核对的标识或出处。没有 DOI 时可填写其他标识、原始链接，或作者与年份、刊物。",
            ).with_details(json!({"record_key":key,"title":title})));
        }
        let separate = ReferenceChoice::Separate;
        let choice = request
            .reference_choices
            .get(key)
            .or_else(|| renamed.then_some(&separate));
        if matches!(choice, Some(ReferenceChoice::Skip)) {
            skipped_papers.insert(row.record_key.clone());
            result.skipped.insert(row.record_key.clone());
            continue;
        }
        for identifier in reference_keys(source).into_iter().collect::<BTreeSet<_>>() {
            if let Some(other) = incoming_identifiers.insert(identifier, key) {
                return Err(Error::new(
                    "REFERENCE_PACKAGE_CONFLICT",
                    "包内多条文献使用相同标识，请保留一个文献记录键供各选题引用",
                )
                .with_details(json!({"record_key":key,"other_record_key":other})));
            }
        }
        if let Some(previous) = previous {
            if matches!(choice, Some(ReferenceChoice::Reuse { id, .. }) if *id != previous) {
                return Err(Error::new(
                    "IMPORT_MAPPING_CONFLICT",
                    "此文献已导入，复用目标与已有映射不同",
                ));
            }
            if files.is_empty() {
                continue;
            }
        }
        let mut exact = BTreeSet::new();
        if let Some(id) = row.id.filter(|id| known.fields.contains_key(id)) {
            exact.insert(id);
        }
        for id in reference_keys(source) {
            exact.extend(known.by_identifier.get(&id).into_iter().flatten().copied());
        }
        for file in &files {
            exact.extend(
                known
                    .by_hash
                    .get(&file.file.sha256)
                    .into_iter()
                    .flatten()
                    .copied(),
            );
        }
        let mut candidates = exact.clone();
        if let Some(url) = reference_url(source).and_then(|url| known.by_url.get(url)) {
            candidates.extend(url);
        }
        let source_authors = authors(source);
        let year = source.get("year").and_then(Value::as_i64);
        for id in known.by_title.get(&normalize(title)).into_iter().flatten() {
            let candidate = &known.fields[id];
            if (!source_authors.is_empty() && source_authors == authors(candidate))
                || (year.is_some() && year == candidate.get("year").and_then(Value::as_i64))
            {
                candidates.insert(*id);
            }
        }
        if let Some(previous) = previous {
            candidates = BTreeSet::from([previous]);
            exact = candidates.clone();
        }
        let pdf_differs = |id: Uuid| {
            let known_files = known.file_list(id);
            !known_files.is_empty()
                && files.iter().any(|incoming| {
                    !known_files
                        .iter()
                        .any(|(_, local)| local.sha256 == incoming.file.sha256)
                })
        };
        let adds_pdf = |id: Uuid| {
            let known_files = known.file_list(id);
            files.iter().any(|incoming| {
                !known_files
                    .iter()
                    .any(|(_, local)| local.sha256 == incoming.file.sha256)
            })
        };
        let automatically_reuse = candidates.first().copied().filter(|id| {
            candidates.len() == 1
                && exact.contains(id)
                && !pdf_differs(*id)
                && (!read_only_reuse || !adds_pdf(*id))
                && (previous.is_some() || !different_metadata(source, &known.fields[id]))
        });
        let (resolved, keep_pdfs) = match choice {
            Some(ReferenceChoice::Reuse { id, keep_incoming_pdfs }) if candidates.contains(id)
                && !(read_only_reuse && *keep_incoming_pdfs && adds_pdf(*id)) => (Some(*id), *keep_incoming_pdfs),
            Some(ReferenceChoice::Separate) if identifiable && previous.is_none() && (!candidates.is_empty() || renamed) => (None, true),
            Some(ReferenceChoice::Separate) if previous.is_some() => (previous, true),
            Some(_) => return Err(Error::new("INVALID_IMPORT_OPTIONS", "文献处理选项已失效，请重新选择")
                .with_details(json!({"record_key":key}))),
            None if automatically_reuse.is_some() => (automatically_reuse, true),
            None if candidates.is_empty() && identifiable => continue,
            None if candidates.is_empty() => return Err(Error::new("REFERENCE_METADATA_REQUIRED",
                "带 PDF 的文献需要题名及可核对的标识或出处。没有 DOI 时可填写其他标识、原始链接，或作者与年份、刊物。")
                .with_details(json!({"record_key":key,"title":title}))),
            None => {
                conflicts.push(json!({
                    "record_key":key,"source":paper_details(source),"pdfs":files.iter().map(|f| &f.file).collect::<Vec<_>>(),
                    "can_separate":identifiable && previous.is_none(), "read_only_reuse":read_only_reuse,
                    "candidates":candidates.iter().map(|id| json!({
                        "id":id,"reference":paper_details(&known.fields[id]),
                        "pdfs":known.file_list(*id).iter().map(|(_, pdf)| pdf).collect::<Vec<_>>(),
                        "pdf_differs":pdf_differs(*id)
                    })).collect::<Vec<_>>()
                }));
                continue;
            }
        };
        result.references.insert(row.record_key.clone(), resolved);
        if let Some(id) = resolved {
            let local_files = known.file_list(id);
            for incoming in files {
                if let Some((attachment_id, _)) = local_files
                    .iter()
                    .find(|(_, pdf)| pdf.sha256 == incoming.file.sha256)
                {
                    result
                        .attachments
                        .entry(incoming.attachment.clone())
                        .or_insert(*attachment_id);
                } else if !keep_pdfs && (read_only_reuse || !local_files.is_empty()) {
                    result.skipped.insert(incoming.relation.clone());
                }
            }
        }
    }
    if !conflicts.is_empty() {
        return Err(Error::new(
            "REFERENCE_REVIEW_REQUIRED",
            "请选择文献匹配方式和 PDF 版本后重试",
        )
        .with_details(json!({"conflicts":conflicts})));
    }
    if !skipped_papers.is_empty() {
        for &position in all_order {
            let row = &package.records[position];
            if row.kind != "relation" {
                continue;
            }
            for key in ["from", "to"] {
                if let Some(reference) = row.reference(key)?
                    && let Some(index) = graph.internal(&reference, None)?
                    && skipped_papers.contains(&package.records[index].record_key)
                {
                    result.skipped.insert(row.record_key.clone());
                }
            }
        }
    }
    Ok(result)
}

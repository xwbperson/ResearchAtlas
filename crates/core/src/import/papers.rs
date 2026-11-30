use super::{ExchangeRecord, Graph, ImportRequest, Operation};
use crate::records::{normalize, reference_keys, reference_url, required_string};
use crate::{Error, Fields, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReferenceChoice {
    Reuse {
        id: Uuid,
        keep_incoming_pdfs: bool,
    },
    ReusePackage {
        record_key: String,
        keep_incoming_pdfs: bool,
    },
    Separate,
    Skip,
}

#[derive(Default)]
pub(super) struct Plan {
    pub(super) references: BTreeMap<String, Option<Uuid>>,
    pub(super) unmatched_references: BTreeSet<String>,
    pub(super) attachments: BTreeMap<String, Uuid>,
    pub(super) package_references: BTreeMap<String, String>,
    pub(super) package_attachments: BTreeMap<String, String>,
    package_keep_files: BTreeMap<String, bool>,
    pub(super) skipped: BTreeSet<String>,
}

#[derive(Clone, Serialize)]
struct Pdf {
    name: String,
    sha256: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    archived_records: Vec<ArchivedRecord>,
}

#[derive(Clone, Serialize)]
struct ArchivedRecord {
    id: Uuid,
    kind: &'static str,
    revision: i64,
}

struct IncomingPdf {
    relation: String,
    attachment: String,
    file: Pdf,
}

fn package_root<'a>(key: &'a str, aliases: &'a BTreeMap<String, String>) -> &'a str {
    let mut current = key;
    while let Some(next) = aliases.get(current) {
        current = next;
    }
    current
}

fn incoming_hashes<'a>(files: Option<&'a Vec<IncomingPdf>>) -> BTreeSet<&'a str> {
    files
        .into_iter()
        .flatten()
        .map(|file| file.file.sha256.as_str())
        .collect()
}

fn package_conflict(
    row: &ExchangeRecord,
    candidates: &BTreeSet<String>,
    sources: &HashMap<&str, &ExchangeRecord>,
    files: &HashMap<&str, Vec<IncomingPdf>>,
    imported: &HashMap<String, String>,
    request: &ImportRequest,
    read_only_reuse: bool,
    strict_papers: &HashSet<String>,
) -> Value {
    let key = row.record_key.as_str();
    let hashes = incoming_hashes(files.get(key));
    json!({
        "record_key": key,
        "source": paper_details(&row.fields),
        "pdfs": files.get(key).into_iter().flatten().map(|f| &f.file).collect::<Vec<_>>(),
        "can_separate": !strict_papers.contains(key) || hashes.is_empty() || has_metadata(&row.fields),
        "candidates": [],
        "package_candidates": candidates.iter().map(|key| {
            let source = sources[key.as_str()];
            let candidate_hashes = incoming_hashes(files.get(key.as_str()));
            let is_existing = imported.contains_key(key)
                || matches!(request.reference_choices.get(key), Some(ReferenceChoice::Reuse { .. }));
            json!({
                "record_key": key,
                "reference": paper_details(&source.fields),
                "pdfs": files.get(key.as_str()).into_iter().flatten().map(|f| &f.file).collect::<Vec<_>>(),
                "pdf_differs": candidate_hashes != hashes,
                "adds_incoming_files": hashes.iter().any(|hash| !candidate_hashes.contains(hash)),
                "differences": metadata_differences(&row.fields, &source.fields),
                "read_only_reuse": read_only_reuse && is_existing,
            })
        }).collect::<Vec<_>>(),
    })
}

fn text<'a>(fields: &'a Fields, key: &str) -> &'a str {
    fields
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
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

fn matches_attribution(source_authors: &[String], year: Option<i64>, candidate: &Fields) -> bool {
    (!source_authors.is_empty() && source_authors == authors(candidate))
        || year.is_some_and(|year| candidate.get("year").and_then(Value::as_i64) == Some(year))
}

fn collapse_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn equivalent_package_metadata(source: &Fields, candidate: &Fields) -> bool {
    let canonical = |fields: &Fields| {
        let mut comparable = fields.clone();
        if let Some(url) = reference_url(fields) {
            comparable.insert("url".into(), json!(url));
        }
        if let Some(value) = fields.get("abstract").and_then(Value::as_str) {
            comparable.insert("abstract".into(), json!(collapse_whitespace(value)));
        }
        comparable
    };
    source == candidate || canonical(source) == canonical(candidate)
}

fn has_metadata(fields: &Fields) -> bool {
    !reference_keys(fields).is_empty()
        || reference_url(fields).is_some()
        || ((!authors(fields).is_empty() || !text(fields, "publisher").is_empty())
            && (fields.get("year").is_some_and(Value::is_i64) || !text(fields, "venue").is_empty()))
}

fn paper_details(fields: &Fields) -> Value {
    let mut details = Fields::new();
    for key in ["title", "type", "doi", "venue", "publisher", "url"] {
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
    let abstract_text = text(fields, "abstract");
    if !abstract_text.is_empty() {
        let mut chars = abstract_text.chars();
        let excerpt: String = chars.by_ref().take(1200).collect();
        details.insert("abstract_excerpt".into(), json!(excerpt));
        details.insert("abstract_truncated".into(), json!(chars.next().is_some()));
    }
    json!(details)
}

fn metadata_differences(source: &Fields, local: &Fields) -> Vec<&'static str> {
    let mut differences = Vec::new();
    let identities = reference_keys(source);
    let other = reference_keys(local);
    let unmatched = |left: &[String], right: &[String]| {
        left.iter().any(|key| {
            key.split_once(':').is_some_and(|(scheme, _)| {
                let mut comparable = right
                    .iter()
                    .filter(|value| {
                        value
                            .split_once(':')
                            .is_some_and(|(kind, _)| kind == scheme)
                    })
                    .peekable();
                comparable.peek().is_some() && !comparable.any(|value| value == key)
            })
        })
    };
    if unmatched(&identities, &other) || unmatched(&other, &identities) {
        differences.push("identifiers");
    }
    for field in ["title", "venue", "publisher"] {
        let a = text(source, field);
        let b = text(local, field);
        if !a.is_empty() && !b.is_empty() && normalize(a) != normalize(b) {
            differences.push(field);
        }
    }
    let source_type = text(source, "type");
    let local_type = text(local, "type");
    if !source_type.is_empty()
        && !local_type.is_empty()
        && source_type != "other"
        && local_type != "other"
        && source_type != local_type
    {
        differences.push("type");
    }
    let a = authors(source);
    let b = authors(local);
    if !a.is_empty() && !b.is_empty() && a != b {
        differences.push("authors");
    }
    if matches!((source.get("year").and_then(Value::as_i64),local.get("year").and_then(Value::as_i64)), (Some(a),Some(b)) if a!=b)
    {
        differences.push("year");
    }
    if matches!((reference_url(source), reference_url(local)), (Some(a), Some(b)) if a != b) {
        differences.push("url");
    }
    let source_abstract = text(source, "abstract");
    let local_abstract = text(local, "abstract");
    if !source_abstract.is_empty() && !local_abstract.is_empty() {
        if collapse_whitespace(source_abstract) != collapse_whitespace(local_abstract) {
            differences.push("abstract");
        }
    }
    differences
}

#[derive(Default)]
struct LibraryIndex {
    fields: BTreeMap<Uuid, Fields>,
    archived: BTreeMap<Uuid, ArchivedRecord>,
    by_identifier: HashMap<String, BTreeSet<Uuid>>,
    by_title: HashMap<String, BTreeSet<Uuid>>,
    by_url: HashMap<String, BTreeSet<Uuid>>,
    by_hash: HashMap<String, BTreeSet<Uuid>>,
    pdfs: BTreeMap<Uuid, Vec<(Uuid, Pdf)>>,
}

impl LibraryIndex {
    fn load(db: &Connection) -> Result<Self> {
        let mut index = Self::default();
        let mut papers = db.prepare(
            "SELECT id, fields, archived_at, revision FROM records WHERE kind='reference' AND deleted_at IS NULL",
        )?;
        for row in papers.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })? {
            let (id, fields, archived, revision) = row?;
            let id = crate::diagnostics::parse_id(&id)?;
            if archived.is_some() {
                index.archived.insert(
                    id,
                    ArchivedRecord {
                        id,
                        kind: "reference",
                        revision,
                    },
                );
            }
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
                index.by_url.entry(url).or_default().insert(id);
            }
            index.fields.insert(id, fields);
        }
        let mut files = db.prepare(
            "SELECT link.scope_id, attachment.id, attachment.fields, attachment.archived_at,
                    attachment.revision, link.id, link.archived_at, link.revision
             FROM records link
             JOIN records paper ON paper.id=link.scope_id AND paper.kind='reference' AND paper.deleted_at IS NULL
             JOIN records attachment ON attachment.id=json_extract(link.fields,'$.to_id')
                  AND attachment.kind='attachment' AND attachment.deleted_at IS NULL
             WHERE link.kind='relation' AND link.deleted_at IS NULL
                 AND json_extract(link.fields,'$.relation_type')='attachment_link'
             ORDER BY (attachment.archived_at IS NOT NULL OR link.archived_at IS NOT NULL), attachment.id, link.id",
        )?;
        for row in files.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, i64>(7)?,
            ))
        })? {
            let (
                paper,
                attachment,
                fields,
                attachment_archived,
                attachment_revision,
                link,
                link_archived,
                link_revision,
            ) = row?;
            let fields = serde_json::from_str::<Fields>(&fields)?;
            let id = crate::diagnostics::parse_id(&paper)?;
            let attachment_id = crate::diagnostics::parse_id(&attachment)?;
            let mut archived_records = Vec::new();
            if attachment_archived.is_some() {
                archived_records.push(ArchivedRecord {
                    id: attachment_id,
                    kind: "attachment",
                    revision: attachment_revision,
                });
            }
            if link_archived.is_some() {
                archived_records.push(ArchivedRecord {
                    id: crate::diagnostics::parse_id(&link)?,
                    kind: "relation",
                    revision: link_revision,
                });
            }
            let file = Pdf {
                name: text(&fields, "display_name").to_owned(),
                sha256: required_string(&fields, "sha256")?.to_owned(),
                archived_records,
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
                .push((attachment_id, file));
        }
        Ok(index)
    }

    fn file_list(&self, id: Uuid) -> &[(Uuid, Pdf)] {
        self.pdfs.get(&id).map(Vec::as_slice).unwrap_or_default()
    }

    fn required_restore(&self, id: Uuid, files: &[&IncomingPdf]) -> Vec<ArchivedRecord> {
        let mut records = BTreeMap::new();
        if let Some(record) = self.archived.get(&id) {
            records.insert(record.id, record.clone());
        }
        for file in files {
            if let Some((_, existing)) = self
                .file_list(id)
                .iter()
                .find(|(_, existing)| existing.sha256 == file.file.sha256)
            {
                for record in &existing.archived_records {
                    records.insert(record.id, record.clone());
                }
            }
        }
        records.into_values().collect()
    }

    fn pdf_differs(&self, id: Uuid, files: &[&IncomingPdf]) -> bool {
        !self.file_list(id).is_empty() && self.adds_incoming_files(id, files)
    }

    fn adds_incoming_files(&self, id: Uuid, files: &[&IncomingPdf]) -> bool {
        let known_files = self.file_list(id);
        files.iter().any(|incoming| {
            !known_files
                .iter()
                .any(|(_, local)| local.sha256 == incoming.file.sha256)
        })
    }
}

fn local_conflict(
    row: &ExchangeRecord,
    files: &[&IncomingPdf],
    candidates: &BTreeSet<Uuid>,
    known: &LibraryIndex,
    read_only_reuse: bool,
    can_separate: bool,
) -> Value {
    json!({
        "record_key":row.record_key,"source":paper_details(&row.fields),
        "pdfs":files.iter().map(|file| &file.file).collect::<Vec<_>>(),
        "can_separate":can_separate,"read_only_reuse":read_only_reuse,
        "candidates":candidates.iter().map(|id| json!({
            "id":id,"reference":paper_details(&known.fields[id]),
            "pdfs":known.file_list(*id).iter().map(|(_, pdf)| pdf).collect::<Vec<_>>(),
            "pdf_differs":known.pdf_differs(*id, files),
            "adds_incoming_files":known.adds_incoming_files(*id, files),
            "differences":metadata_differences(&row.fields, &known.fields[id]),
            "archived_records":known.required_restore(*id,files)
        })).collect::<Vec<_>>()
    })
}

pub(super) fn plan(
    db: &Connection,
    graph: &Graph<'_>,
    order: &[usize],
    all_order: &[usize],
    request: &ImportRequest,
    read_only_reuse: bool,
    strict_papers: &HashSet<String>,
) -> Result<Plan> {
    let package = graph.package;
    let incoming_refs: Vec<_> = order
        .iter()
        .map(|&index| &package.records[index])
        .filter(|row| row.kind == "reference" && row.op == Operation::Create)
        .collect();
    for key in request.reference_choices.keys() {
        if !incoming_refs.iter().any(|row| row.record_key == *key) {
            return Err(Error::new(
                "INVALID_IMPORT_OPTIONS",
                "文献处理选项必须指向当前选区内的文献",
            ));
        }
    }
    let mut result = Plan::default();
    if incoming_refs.is_empty() {
        return Ok(result);
    }
    let known = LibraryIndex::load(db)?;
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
        if paper.kind != "reference" || attachment.kind != "attachment" {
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
                    archived_records: Vec::new(),
                },
            });
    }
    let already_imported: HashMap<_, _> = db
        .prepare("SELECT record_key,target_id FROM import_mappings WHERE package_id=?1")?
        .query_map([package.manifest.package_id.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut pending_papers = BTreeSet::new();
    for &position in order {
        let row = &package.records[position];
        if already_imported.contains_key(&row.record_key)
            || request.skip_records.contains(&row.record_key)
            || matches!(
                request.reference_choices.get(&row.record_key),
                Some(ReferenceChoice::Skip)
            )
        {
            continue;
        }
        if row.kind == "reference" {
            pending_papers.insert(row.record_key.clone());
        }
        let mut references = Vec::new();
        if row.kind == "relation" {
            references.extend(
                [row.reference("from")?, row.reference("to")?]
                    .into_iter()
                    .flatten(),
            );
        }
        references.extend(
            graph
                .markdown_refs
                .get(&position)
                .into_iter()
                .flatten()
                .map(|(reference, _)| reference.clone()),
        );
        for reference in references {
            if let Some(index) = graph.internal(&reference, None)? {
                let target = &package.records[index];
                if target.kind == "reference"
                    && !matches!(
                        request.reference_choices.get(&target.record_key),
                        Some(ReferenceChoice::Skip)
                    )
                {
                    pending_papers.insert(target.record_key.clone());
                }
            }
        }
    }
    let sources: HashMap<&str, &ExchangeRecord> = incoming_refs
        .iter()
        .map(|row| (row.record_key.as_str(), *row))
        .collect();
    let mut by_identifier: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut by_hash: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut by_title: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut by_url: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut package_conflicts = Vec::new();
    for row in &incoming_refs {
        if row.op != Operation::Create {
            continue;
        }
        let key = row.record_key.as_str();
        let choice = request.reference_choices.get(key);
        if matches!(choice, Some(ReferenceChoice::Skip)) {
            continue;
        }
        let identifiers = reference_keys(&row.fields)
            .into_iter()
            .collect::<BTreeSet<_>>();
        let hashes = incoming_hashes(incoming_files.get(key));
        let mut exact = BTreeSet::new();
        for identifier in &identifiers {
            exact.extend(by_identifier.get(identifier).into_iter().flatten().cloned());
        }
        for hash in &hashes {
            exact.extend(by_hash.get(*hash).into_iter().flatten().cloned());
        }
        let title = normalize(text(&row.fields, "title"));
        let url = reference_url(&row.fields);
        let source_authors = authors(&row.fields);
        let year = row.fields.get("year").and_then(Value::as_i64);
        let mut candidates = exact.clone();
        if let Some(matches) = url.as_ref().and_then(|url| by_url.get(url)) {
            candidates.extend(matches.iter().cloned());
        }
        for key in by_title.get(&title).into_iter().flatten() {
            if matches_attribution(&source_authors, year, &sources[key.as_str()].fields) {
                candidates.insert(key.clone());
            }
        }
        let previous = already_imported.get(key);
        if previous.is_none() && !candidates.is_empty() {
            match choice {
                Some(ReferenceChoice::ReusePackage {
                    record_key,
                    keep_incoming_pdfs,
                }) => {
                    let target = package_root(record_key, &result.package_references).to_owned();
                    if !candidates.contains(&target) {
                        return Err(Error::new(
                            "INVALID_IMPORT_OPTIONS",
                            "包内文献复用选项已失效，请重新选择",
                        )
                        .with_details(json!({"record_key":key})));
                    }
                    result.package_references.insert(key.into(), target);
                    result
                        .package_keep_files
                        .insert(key.into(), *keep_incoming_pdfs);
                }
                Some(ReferenceChoice::Separate) => {
                    if strict_papers.contains(key)
                        && !hashes.is_empty()
                        && !has_metadata(&row.fields)
                    {
                        return Err(Error::new(
                            "REFERENCE_METADATA_REQUIRED",
                            "另建带附件的文献需要题名及可核对的标识或出处",
                        )
                        .with_details(json!({"record_key":key})));
                    }
                    result.references.insert(key.into(), None);
                }
                Some(ReferenceChoice::Reuse { .. }) => {}
                None if candidates.len() == 1 && row.id.is_none() => {
                    let candidate = candidates.first().expect("one candidate");
                    let source = sources[candidate.as_str()];
                    if exact.contains(candidate)
                        && source.id.is_none()
                        && equivalent_package_metadata(&source.fields, &row.fields)
                        && incoming_hashes(incoming_files.get(candidate.as_str())) == hashes
                    {
                        result
                            .package_references
                            .insert(key.into(), candidate.clone());
                        result.package_keep_files.insert(key.into(), true);
                    } else {
                        package_conflicts.push(package_conflict(
                            row,
                            &candidates,
                            &sources,
                            &incoming_files,
                            &already_imported,
                            request,
                            read_only_reuse,
                            strict_papers,
                        ));
                    }
                }
                None => package_conflicts.push(package_conflict(
                    row,
                    &candidates,
                    &sources,
                    &incoming_files,
                    &already_imported,
                    request,
                    read_only_reuse,
                    strict_papers,
                )),
                Some(ReferenceChoice::Skip) => unreachable!(),
            }
        } else if let Some(ReferenceChoice::ReusePackage { record_key, .. }) = choice {
            let same_mapping = previous.is_some() && already_imported.get(record_key) == previous;
            if !same_mapping {
                return Err(Error::new(
                    "IMPORT_MAPPING_CONFLICT",
                    "文献已导入或包内复用目标不在当前范围，不能重新映射",
                )
                .with_details(json!({"record_key":key})));
            }
        }
        let group = package_root(key, &result.package_references).to_owned();
        for identifier in identifiers {
            by_identifier
                .entry(identifier)
                .or_default()
                .insert(group.clone());
        }
        for hash in hashes {
            by_hash
                .entry(hash.to_owned())
                .or_default()
                .insert(group.clone());
        }
        if let Some(url) = url {
            by_url.entry(url).or_default().insert(group.clone());
        }
        if !title.is_empty() {
            by_title.entry(title).or_default().insert(group);
        }
    }
    if !package_conflicts.is_empty() {
        return Err(
            Error::new("REFERENCE_REVIEW_REQUIRED", "请选择包内重复文献的处理方式")
                .with_details(json!({"conflicts":package_conflicts})),
        );
    }
    let mut conflicts = Vec::new();
    let mut skipped_papers = BTreeSet::new();
    for row in incoming_refs.iter().copied() {
        let source = &row.fields;
        let key = row.record_key.as_str();
        let previous = already_imported
            .get(key)
            .map(|value| crate::diagnostics::parse_id(value))
            .transpose()?;
        let has_pending = pending_papers.contains(key);
        let files = incoming_files
            .get(key)
            .into_iter()
            .flatten()
            .filter(|file| !already_imported.contains_key(&file.relation))
            .collect::<Vec<_>>();
        let files_to_review = if previous.is_some() && has_pending {
            incoming_files
                .get(key)
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
        } else {
            files.clone()
        };
        let renamed = request.rename.contains_key(key);
        if renamed && (request.topics_only || request.reference_choices.contains_key(key)) {
            return Err(Error::new(
                "INVALID_IMPORT_OPTIONS",
                "请选择文献冲突中的处理方式",
            ));
        }
        let title = required_string(source, "title")?;
        let identifiable = !strict_papers.contains(key) || files.is_empty() || has_metadata(source);
        if renamed && !identifiable {
            return Err(Error::new(
                "REFERENCE_METADATA_REQUIRED",
                "带附件的文献需要题名及可核对的标识或出处。没有 DOI 时可填写其他标识、原始链接，或作者与年份、刊物。",
            ).with_details(json!({"record_key":key,"title":title})));
        }
        let separate = ReferenceChoice::Separate;
        let selected = request
            .reference_choices
            .get(key)
            .or_else(|| renamed.then_some(&separate));
        let previous_package_choice = match (previous, selected) {
            (
                Some(id),
                Some(ReferenceChoice::ReusePackage {
                    keep_incoming_pdfs, ..
                }),
            ) => Some(ReferenceChoice::Reuse {
                id,
                keep_incoming_pdfs: *keep_incoming_pdfs,
            }),
            _ => None,
        };
        let choice = previous_package_choice.as_ref().or(selected);
        if matches!(choice, Some(ReferenceChoice::Skip)) {
            skipped_papers.insert(row.record_key.clone());
            result.skipped.insert(row.record_key.clone());
            continue;
        }
        if let Some(id) = previous {
            super::require_previous_record(db, row, id).map_err(|mut error| {
                error.details["reference_skip_supported"] = json!(true);
                error
            })?;
        }
        if result.package_references.contains_key(key) || result.references.get(key) == Some(&None)
        {
            continue;
        }
        if let Some(previous) = previous {
            if matches!(choice, Some(ReferenceChoice::Reuse { id, .. }) if *id != previous) {
                return Err(Error::new(
                    "IMPORT_MAPPING_CONFLICT",
                    "此文献已导入，复用目标与已有映射不同",
                ));
            }
            if files.is_empty()
                && (!has_pending
                    || known
                        .required_restore(previous, &files_to_review)
                        .is_empty())
            {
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
        if let Some(url) = reference_url(source).and_then(|url| known.by_url.get(&url)) {
            candidates.extend(url);
        }
        let source_authors = authors(source);
        let year = source.get("year").and_then(Value::as_i64);
        for id in known.by_title.get(&normalize(title)).into_iter().flatten() {
            let candidate = &known.fields[id];
            if matches_attribution(&source_authors, year, candidate) {
                candidates.insert(*id);
            }
        }
        if let Some(previous) = previous {
            candidates = BTreeSet::from([previous]);
            exact = candidates.clone();
        }
        let pdf_differs = |id: Uuid| known.pdf_differs(id, &files_to_review);
        let adds_pdf = |id| known.adds_incoming_files(id, &files);
        let automatically_reuse = candidates.first().copied().filter(|id| {
            candidates.len() == 1
                && exact.contains(id)
                && !pdf_differs(*id)
                && known.required_restore(*id, &files_to_review).is_empty()
                && (!read_only_reuse || !adds_pdf(*id))
                && (previous.is_some()
                    || metadata_differences(source, &known.fields[id]).is_empty())
        });
        let conflict = || {
            local_conflict(
                row,
                &files_to_review,
                &candidates,
                &known,
                read_only_reuse,
                identifiable && previous.is_none(),
            )
        };
        let (resolved, keep_pdfs) = match choice {
            Some(ReferenceChoice::Reuse { id, .. }) if candidates.contains(id)
                && !known.required_restore(*id, &files_to_review).is_empty() => {
                    conflicts.push(conflict());
                    continue;
                }
            Some(ReferenceChoice::Reuse { id, keep_incoming_pdfs }) if candidates.contains(id)
                && !(read_only_reuse && *keep_incoming_pdfs && adds_pdf(*id)) => (Some(*id), *keep_incoming_pdfs),
            Some(ReferenceChoice::Separate) if identifiable && previous.is_none() && (!candidates.is_empty() || renamed) => (None, true),
            Some(ReferenceChoice::Separate) if previous.is_some_and(|id|
                !known.required_restore(id, &files_to_review).is_empty()) => {
                    conflicts.push(conflict());
                    continue;
                }
            Some(ReferenceChoice::Separate) if previous.is_some() => (previous, true),
            Some(_) => return Err(Error::new("INVALID_IMPORT_OPTIONS", "文献处理选项已失效，请重新选择")
                .with_details(json!({"record_key":key}))),
            None if automatically_reuse.is_some() => (automatically_reuse, true),
            None if candidates.is_empty() && identifiable => {
                result.unmatched_references.insert(row.record_key.clone());
                continue;
            }
            None if candidates.is_empty() => return Err(Error::new("REFERENCE_METADATA_REQUIRED",
                "带附件的文献需要题名及可核对的标识或出处。没有 DOI 时可填写其他标识、原始链接，或作者与年份、刊物。")
                .with_details(json!({"record_key":key,"title":title}))),
            None => {
                conflicts.push(conflict());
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
                } else if !keep_pdfs {
                    result.skipped.insert(incoming.relation.clone());
                }
            }
        }
    }
    if !conflicts.is_empty() {
        return Err(Error::new(
            "REFERENCE_REVIEW_REQUIRED",
            "请选择文献匹配方式和附件版本后重试",
        )
        .with_details(json!({"conflicts":conflicts})));
    }
    let mut groups: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    let mut accepted: HashMap<String, BTreeSet<String>> = HashMap::new();
    for row in incoming_refs.iter().copied() {
        let key = row.record_key.as_str();
        if matches!(
            request.reference_choices.get(key),
            Some(ReferenceChoice::Skip)
        ) {
            continue;
        }
        let root = package_root(key, &result.package_references).to_owned();
        let existing = already_imported
            .get(&root)
            .map(|id| crate::diagnostics::parse_id(id))
            .transpose()?
            .or_else(|| result.references.get(&root).copied().flatten());
        let group = existing.map_or_else(|| format!("package:{root}"), |id| format!("local:{id}"));
        let is_alias = result.package_references.contains_key(key);
        let keep = result.package_keep_files.get(key).copied().unwrap_or(true);
        if is_alias
            && pending_papers.contains(key)
            && let Some(id) = existing
        {
            let alias_files = incoming_files
                .get(key)
                .into_iter()
                .flatten()
                .collect::<Vec<_>>();
            if !known.required_restore(id, &alias_files).is_empty() {
                let candidates = BTreeSet::from([id]);
                let can_separate = !already_imported.contains_key(key)
                    && (!strict_papers.contains(key)
                        || alias_files.is_empty()
                        || has_metadata(&row.fields));
                let conflict = local_conflict(
                    row,
                    &alias_files,
                    &candidates,
                    &known,
                    read_only_reuse,
                    can_separate,
                );
                return Err(Error::new(
                    "REFERENCE_REVIEW_REQUIRED",
                    "复用前请处理已归档的文献或附件",
                )
                .with_details(json!({"conflicts":[conflict]})));
            }
        }
        for file in incoming_files.get(key).into_iter().flatten() {
            if result.skipped.contains(&file.relation) {
                continue;
            }
            let local_match = existing.and_then(|id| {
                known
                    .file_list(id)
                    .iter()
                    .find(|(_, local)| local.sha256 == file.file.sha256)
                    .map(|(id, _)| *id)
            });
            let known_hash = local_match.is_some()
                || accepted
                    .get(&group)
                    .is_some_and(|hashes| hashes.contains(&file.file.sha256));
            if is_alias && read_only_reuse && keep && existing.is_some() && local_match.is_none() {
                let candidates = BTreeSet::from([root.clone()]);
                let mut conflict = package_conflict(
                    row,
                    &candidates,
                    &sources,
                    &incoming_files,
                    &already_imported,
                    request,
                    true,
                    strict_papers,
                );
                conflict["package_candidates"][0]["read_only_reuse"] = json!(true);
                return Err(Error::new(
                    "REFERENCE_REVIEW_REQUIRED",
                    "复用已有文献时请选择保留已有附件或另建文献",
                )
                .with_details(json!({"conflicts":[conflict]})));
            }
            if is_alias && !keep && !known_hash {
                result.skipped.insert(file.relation.clone());
                continue;
            }
            if let Some(id) = local_match {
                result
                    .attachments
                    .entry(file.attachment.clone())
                    .or_insert(id);
            }
            accepted
                .entry(group.clone())
                .or_default()
                .insert(file.file.sha256.clone());
            groups
                .entry((group.clone(), file.file.sha256.clone()))
                .or_default()
                .insert(file.attachment.clone());
        }
    }
    let rank: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(rank, &index)| (package.records[index].record_key.as_str(), rank))
        .collect();
    for ((_, hash), attachments) in groups {
        let mut ordered: Vec<_> = attachments.into_iter().collect();
        ordered.sort_by_key(|key| rank.get(key.as_str()).copied().unwrap_or(usize::MAX));
        let mut local = None;
        for key in &ordered {
            let mapped = already_imported
                .get(key)
                .map(|id| crate::diagnostics::parse_id(id))
                .transpose()?
                .or_else(|| result.attachments.get(key).copied());
            if let Some(id) = mapped {
                let record = if already_imported.contains_key(key) {
                    let index = graph
                        .keys
                        .get(key.as_str())
                        .ok_or_else(|| Error::new("INVALID_PACKAGE", "附件映射缺少包内记录"))?;
                    super::require_previous_record(db, &package.records[*index], id)?
                } else {
                    crate::records::require_record(db, id)?
                };
                if record.kind != crate::Kind::Attachment
                    || record.deleted_at.is_some()
                    || text(&record.fields, "sha256") != hash
                {
                    return Err(Error::new(
                        "IMPORT_MAPPING_CONFLICT",
                        "已有附件映射与包内文件不一致",
                    )
                    .with_details(json!({"record_key":key})));
                }
                local.get_or_insert(id);
            }
        }
        let first = ordered.first().cloned();
        for key in &ordered {
            if already_imported.contains_key(key) {
                continue;
            }
            if let Some(id) = local {
                result.package_attachments.remove(key);
                result.attachments.entry(key.clone()).or_insert(id);
            } else if !result.attachments.contains_key(key) && Some(key) != first.as_ref() {
                result
                    .package_attachments
                    .insert(key.clone(), first.clone().expect("nonempty group"));
            }
        }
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

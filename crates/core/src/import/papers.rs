use super::{ExchangeRecord, Graph, ImportRequest, Operation};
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
) -> Value {
    let key = row.record_key.as_str();
    let hashes = incoming_hashes(files.get(key));
    json!({
        "record_key": key,
        "source": paper_details(&row.fields),
        "pdfs": files.get(key).into_iter().flatten().map(|f| &f.file).collect::<Vec<_>>(),
        "can_separate": hashes.is_empty() || has_metadata(&row.fields),
        "candidates": [],
        "package_candidates": candidates.iter().map(|key| {
            let source = sources[key.as_str()];
            let is_existing = imported.contains_key(key)
                || matches!(request.reference_choices.get(key), Some(ReferenceChoice::Reuse { .. }));
            json!({
                "record_key": key,
                "reference": paper_details(&source.fields),
                "pdfs": files.get(key.as_str()).into_iter().flatten().map(|f| &f.file).collect::<Vec<_>>(),
                "pdf_differs": incoming_hashes(files.get(key.as_str())) != hashes,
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
    fn load(db: &Connection) -> Result<Self> {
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
        .filter(|row| row.kind == "reference" && row.op == Operation::Create)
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
                },
            });
    }
    let already_imported: HashMap<_, _> = db
        .prepare("SELECT record_key,target_id FROM import_mappings WHERE package_id=?1")?
        .query_map([package.manifest.package_id.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let sources: HashMap<&str, &ExchangeRecord> = incoming_refs
        .iter()
        .map(|row| (row.record_key.as_str(), *row))
        .collect();
    let mut by_identifier: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut by_hash: HashMap<String, BTreeSet<String>> = HashMap::new();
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
        let mut candidates = BTreeSet::new();
        for identifier in &identifiers {
            candidates.extend(by_identifier.get(identifier).into_iter().flatten().cloned());
        }
        for hash in &hashes {
            candidates.extend(by_hash.get(*hash).into_iter().flatten().cloned());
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
                    if !hashes.is_empty() && !has_metadata(&row.fields) {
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
                    if source.id.is_none()
                        && source.fields == row.fields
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
                "带附件的文献需要题名及可核对的标识或出处。没有 DOI 时可填写其他标识、原始链接，或作者与年份、刊物。")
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

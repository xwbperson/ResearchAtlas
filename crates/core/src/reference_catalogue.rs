use crate::queries::path_titles_with_archive;
use crate::records::{
    ACTIVE_REFERENCE_FIELDS, DOI_RESOLVER_URL_CONDITION, LEGACY_DOI_INDEX_CONDITION,
    doi_registrant, normalize, record_by_id, reference_identifier_index_available, reference_keys,
    reference_lookup_keys, reference_url, require_record, required_string,
};
use crate::{Error, Fields, Kind, Record, Result, Workspace};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CatalogueQuery {
    query: String,
    #[serde(rename = "type")]
    reference_type: Option<String>,
    year: Option<i64>,
    reading_status: Option<String>,
    verification_status: Option<String>,
    source: Option<String>,
    owner_id: Option<Uuid>,
    include_related: bool,
    include_archived: bool,
    cursor: Option<Uuid>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConnectionsQuery {
    id: Uuid,
    owner_id: Option<Uuid>,
    cursor: Option<Uuid>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CandidateQuery {
    fields: Fields,
    owner_id: Option<Uuid>,
    exclude_id: Option<Uuid>,
    cursor: Option<Uuid>,
    limit: Option<u32>,
}

fn normalized_authors(fields: &Fields) -> Vec<String> {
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

impl Workspace {
    pub(crate) fn reference_candidates(&self, query: CandidateQuery) -> Result<Value> {
        crate::domain::validate_fields(Kind::Reference, &query.fields)?;
        let title = normalize(required_string(&query.fields, "title")?);
        let identifiers: BTreeSet<_> = reference_keys(&query.fields).into_iter().collect();
        let lookup = reference_lookup_keys(&query.fields);
        let doi_values: Vec<_> = identifiers
            .iter()
            .filter_map(|key| key.strip_prefix("doi:"))
            .collect();
        let doi_registrants: Vec<_> = doi_values
            .iter()
            .filter_map(|doi| doi_registrant(doi))
            .collect();
        let authors = normalized_authors(&query.fields);
        let year = query.fields.get("year").and_then(Value::as_i64);
        let url = reference_url(&query.fields);
        let search_title = if authors.is_empty() && year.is_none() {
            ""
        } else {
            &title
        };
        let limit = query.limit.unwrap_or(25).clamp(1, 100) as usize;
        self.read(|db, _| {
            if let Some(owner_id) = query.owner_id {
                let owner = require_record(db, owner_id)?;
                if owner.deleted_at.is_some() || !matches!(owner.kind, Kind::Category | Kind::Topic | Kind::Section) {
                    return Err(Error::new("INVALID_PARENT", "请选择可关联文献的活动对象"));
                }
            }
            if let Some(exclude_id) = query.exclude_id {
                let reference = require_record(db, exclude_id)?;
                if reference.deleted_at.is_some() || reference.kind != Kind::Reference {
                    return Err(Error::new("INVALID_INPUT", "排除项必须是可用的文献"));
                }
            }
            let revision: i64 = db.query_row("SELECT revision FROM workspace_meta WHERE singleton=1", [], |row| row.get(0))?;
            let title_candidates = if crate::queries::search_index_available(db)? {
                "SELECT record_id FROM search_index WHERE ?2<>'' AND instr(metadata,?2)>0"
            } else {
                "SELECT id FROM records WHERE kind='reference' AND deleted_at IS NULL AND ?2<>''
                    AND (?4 IS NULL OR id>?4) AND (?5 IS NULL OR id<>?5)"
            };
            // The metadata index folds case and stores the original URL, so it cannot reliably
            // prefilter parsed URLs with equivalent hosts, ports or Unicode representations.
            let indexed = reference_identifier_index_available(db)?;
            let sql = if indexed { format!(
                "WITH possible(id) AS (
                    SELECT record_id FROM reference_identifiers WHERE identifier IN (SELECT value FROM json_each(?1))
                    UNION {title_candidates}
                    UNION SELECT record_id FROM reference_identifiers WHERE {LEGACY_DOI_INDEX_CONDITION}
                        AND EXISTS (SELECT 1 FROM json_each(?6) WHERE instr(identifier,value)>0
                            OR instr(identifier,'%')>0 OR instr(identifier,'#')>0)
                    UNION SELECT id FROM records WHERE kind='reference' AND deleted_at IS NULL
                        AND json_type(fields,'$.url')='text' AND (?4 IS NULL OR id>?4)
                        AND (?5 IS NULL OR id<>?5)
                        AND (?3 OR (?7<>'[]' AND {DOI_RESOLVER_URL_CONDITION}
                            AND (instr(json_extract(fields,'$.url'),'%')>0 OR EXISTS
                                (SELECT 1 FROM json_each(?7) WHERE instr(lower(json_extract(fields,'$.url')),value)>0))))
                 )
                 SELECT ref.id,ref.fields FROM possible JOIN records ref ON ref.id=possible.id
                 WHERE ref.kind='reference' AND ref.deleted_at IS NULL AND (?4 IS NULL OR ref.id>?4)
                   AND (?5 IS NULL OR ref.id<>?5)
                 ORDER BY ref.id"
            ) } else { ACTIVE_REFERENCE_FIELDS.to_owned() };
            let mut statement = db.prepare(&sql)?;
            let cursor = query.cursor.map(|id| id.to_string());
            let exclude = query.exclude_id.map(|id| id.to_string());
            let mut rows = if indexed {
                statement.query(params![serde_json::to_string(&lookup)?,search_title,url.is_some(),cursor,exclude,
                    serde_json::to_string(&doi_values)?,serde_json::to_string(&doi_registrants)?])?
            } else {
                statement.query(params![cursor,exclude])?
            };
            let mut items = Vec::new();
            let mut last = None;
            let mut has_more = false;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let raw: String = row.get(1)?;
                let fields: Fields = serde_json::from_str(&raw)?;
                let mut reasons = Vec::new();
                if reference_keys(&fields).iter().any(|key| identifiers.contains(key)) { reasons.push("identifier"); }
                if url.as_ref().is_some_and(|value| reference_url(&fields).as_ref()==Some(value)) {
                    reasons.push("url");
                }
                if fields.get("title").and_then(Value::as_str).is_some_and(|value| normalize(value)==title) {
                    if !authors.is_empty() && normalized_authors(&fields)==authors { reasons.push("title_author"); }
                    if year.is_some() && fields.get("year").and_then(Value::as_i64)==year { reasons.push("title_year"); }
                }
                if reasons.is_empty() { continue; }
                if items.len()==limit { has_more=true; break; }
                let record = read_record(db, &id)?;
                let link = if let Some(owner) = query.owner_id {
                    let linked: Option<String> = db.query_row(
                        "SELECT id FROM records WHERE kind='relation' AND deleted_at IS NULL AND scope_id=?1
                         AND json_extract(fields,'$.relation_type')='reference_link' AND json_extract(fields,'$.to_id')=?2 LIMIT 1",
                        params![owner.to_string(),id], |row|row.get(0),
                    ).optional()?;
                    linked.map(|id| read_record(db,&id)).transpose()?
                } else { None };
                last=Some(record.id);
                items.push(json!({"record":record,"reasons":reasons,"link":link}));
            }
            Ok(json!({"items":items,"next_cursor":if has_more {last} else {None},"workspace_revision":revision}))
        })
    }

    pub(crate) fn reference_catalogue(&self, query: CatalogueQuery) -> Result<Value> {
        self.read(|db, _| {
            if let Some(id) = query.owner_id {
                let Some(owner) = record_by_id(db, id)? else {
                    return Ok(json!({"items":[],"next_cursor":null}));
                };
                if owner.deleted_at.is_some() || (!query.include_archived && path_titles_with_archive(db, &owner)?.1) {
                    return Ok(json!({"items":[],"next_cursor":null}));
                }
            }
            let text = normalize(&query.query);
            let search_index = if text.is_empty() {
                ""
            } else {
                crate::queries::require_search_index(db)?;
                "LEFT JOIN search_index AS idx ON idx.record_id=ref.id"
            };
            let search_predicate = if text.is_empty() {
                "?9=''"
            } else {
                "(instr(idx.metadata,?9)>0 OR instr(CAST(json_extract(ref.fields,'$.year') AS TEXT),?9)>0)"
            };
            let limit = query.limit.unwrap_or(50).clamp(1, 500) as usize;
            let related_owners = crate::queries::MATERIAL_OWNERS;
            let mut statement = db.prepare(&format!(
                "{related_owners}
                 SELECT ref.id FROM records ref {search_index}
                 WHERE ref.kind='reference' AND ref.deleted_at IS NULL
                   AND (?4 IS NULL OR ref.id>?4)
                   AND (?2 OR ref.archived_at IS NULL)
                   AND (?5 IS NULL OR json_extract(ref.fields,'$.type')=?5)
                   AND (?6 IS NULL OR json_extract(ref.fields,'$.year')=?6)
                   AND (?7 IS NULL OR coalesce(json_extract(ref.fields,'$.reading_status'),'unread')=?7)
                   AND (?8 IS NULL OR coalesce(json_extract(ref.fields,'$.verification_status'),'unverified')=?8)
                   AND (?11 IS NULL OR ref.source=?11)
                   AND {search_predicate}
                   AND (?1 IS NULL OR ref.id IN (
                       SELECT json_extract(link.fields,'$.to_id') FROM owners
                       JOIN records owner ON owner.id=owners.id
                       JOIN records link ON link.scope_id=owner.id
                       WHERE link.kind='relation' AND link.deleted_at IS NULL
                         AND owner.deleted_at IS NULL AND (?2 OR (link.archived_at IS NULL AND owner.archived_at IS NULL))
                         AND json_extract(link.fields,'$.relation_type')='reference_link'))
                 ORDER BY ref.id LIMIT ?10"
            ))?;
            let ids = statement.query_map(
                params![query.owner_id.map(|id|id.to_string()), query.include_archived, !query.include_related,
                    query.cursor.map(|id|id.to_string()), query.reference_type, query.year,
                    query.reading_status, query.verification_status, text,
                    (limit+1) as i64, query.source],
                |row| row.get::<_, String>(0),
            )?.collect::<std::result::Result<Vec<_>, _>>()?;
            let items = ids.iter().take(limit).map(|id| read_record(db,id)).collect::<Result<Vec<_>>>()?;
            let next_cursor = (ids.len()>limit).then(|| items.last().map(|record|record.id)).flatten();
            Ok(json!({"items":items,"next_cursor":next_cursor}))
        })
    }

    pub(crate) fn reference_connections(&self, query: ConnectionsQuery) -> Result<Value> {
        self.read(|db, _| {
            let reference = require_record(db, query.id)?;
            if reference.kind!=Kind::Reference || reference.deleted_at.is_some() {
                return Err(Error::new("INVALID_INPUT", "请选择可用的文献"));
            }
            let limit = query.limit.unwrap_or(50).clamp(1, 500) as usize;
            let mut statement = db.prepare(
                "SELECT link.id, owner.id, (SELECT count(*) FROM records evidence
                     WHERE evidence.kind='reference_evidence' AND evidence.scope_id=link.id AND evidence.deleted_at IS NULL)
                 FROM records link JOIN records owner ON owner.id=link.scope_id
                 WHERE link.kind='relation' AND link.deleted_at IS NULL AND owner.deleted_at IS NULL
                   AND json_extract(link.fields,'$.relation_type')='reference_link'
                   AND json_extract(link.fields,'$.to_id')=?1 AND (?2 IS NULL OR link.id>?2)
                   AND (?4 IS NULL OR owner.id=?4)
                 ORDER BY link.id LIMIT ?3"
            )?;
            let links = statement.query_map(
                params![query.id.to_string(),query.cursor.map(|id|id.to_string()),(limit+1) as i64,
                    query.owner_id.map(|id|id.to_string())],
                |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,i64>(2)?)),
            )?.collect::<std::result::Result<Vec<_>, _>>()?;
            let mut items=Vec::new();
            for (id,owner_id,evidence_count) in links.iter().take(limit) {
                let link=read_record(db,id)?;
                let owner=read_record(db,owner_id)?;
                let (path, archived_path)=path_titles_with_archive(db,&owner)?;
                items.push(json!({"link":link,"owner":owner,"path":path,"archived_path":archived_path,"evidence_count":evidence_count}));
            }
            let next_cursor = (links.len()>limit).then(|| links.get(limit-1).map(|(id,_,_)|id)).flatten();
            Ok(json!({"items":items,"next_cursor":next_cursor}))
        })
    }
}

fn read_record(db: &rusqlite::Connection, id: &str) -> Result<Record> {
    let id =
        Uuid::parse_str(id).map_err(|_| Error::new("WORKSPACE_CORRUPT", "文献或关联 ID 无效"))?;
    require_record(db, id)
}

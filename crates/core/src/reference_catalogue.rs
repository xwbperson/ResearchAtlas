use crate::queries::path_titles_with_archive;
use crate::records::{normalize, require_record};
use crate::{Error, Kind, Record, Result, Workspace};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};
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
    owner_id: Option<Uuid>,
    include_archived: bool,
    cursor: Option<Uuid>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConnectionsQuery {
    id: Uuid,
    cursor: Option<Uuid>,
    limit: Option<u32>,
}

impl Workspace {
    pub(crate) fn reference_catalogue(&self, query: CatalogueQuery) -> Result<Value> {
        self.read(|db, _| {
            let text = normalize(&query.query);
            let search_index = if text.is_empty() {
                ""
            } else {
                "LEFT JOIN search_index AS idx ON idx.record_id=ref.id"
            };
            let search_predicate = if text.is_empty() {
                "?7=''"
            } else {
                "(instr(idx.metadata,?7)>0 OR instr(CAST(json_extract(ref.fields,'$.year') AS TEXT),?7)>0)"
            };
            let limit = query.limit.unwrap_or(50).clamp(1, 500) as usize;
            let mut statement = db.prepare(&format!(
                "SELECT ref.id FROM records ref {search_index}
                 WHERE ref.kind='reference' AND ref.deleted_at IS NULL
                   AND (?1 IS NULL OR ref.id>?1)
                   AND (?2 OR ref.archived_at IS NULL)
                   AND (?3 IS NULL OR json_extract(ref.fields,'$.type')=?3)
                   AND (?4 IS NULL OR json_extract(ref.fields,'$.year')=?4)
                   AND (?5 IS NULL OR coalesce(json_extract(ref.fields,'$.reading_status'),'unread')=?5)
                   AND (?6 IS NULL OR coalesce(json_extract(ref.fields,'$.verification_status'),'unverified')=?6)
                   AND {search_predicate}
                   AND (?8 IS NULL OR EXISTS (
                       SELECT 1 FROM records link JOIN records owner ON owner.id=link.scope_id
                       WHERE link.scope_id=?8 AND link.kind='relation' AND link.deleted_at IS NULL
                         AND owner.deleted_at IS NULL AND (?2 OR (link.archived_at IS NULL AND owner.archived_at IS NULL))
                         AND json_extract(link.fields,'$.relation_type')='reference_link'
                         AND json_extract(link.fields,'$.to_id')=ref.id))
                 ORDER BY ref.id LIMIT ?9"
            )).map_err(|error| match error.to_string().contains("no such table: search_index") {
                true => Error::new("INDEX_UNAVAILABLE", "搜索索引缺失，请重建索引"),
                false => error.into(),
            })?;
            let ids = statement.query_map(
                params![query.cursor.map(|id|id.to_string()), query.include_archived, query.reference_type,
                    query.year, query.reading_status, query.verification_status, text, query.owner_id.map(|id|id.to_string()),
                    (limit+1) as i64],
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
                 ORDER BY link.id LIMIT ?3"
            )?;
            let links = statement.query_map(
                params![query.id.to_string(),query.cursor.map(|id|id.to_string()),(limit+1) as i64],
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

use crate::journal::FileChanges;
use crate::records::{
    ACTIVE_TREE_FILTER, active_children, active_tree_records, index_reference_identifiers,
    normalize, record_by_id, require_record, required_string,
};
use crate::{Error, Kind, Record, RecordQuery, Result, Workspace};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct TreeQuery {
    pub root: Option<Uuid>,
    pub depth: Option<u32>,
    #[serde(default)]
    pub include_archived: bool,
}

#[derive(Debug, Serialize)]
pub struct TreeEntry {
    pub depth: u32,
    pub record: Record,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TreeSnapshotQuery {
    include_archived: bool,
    known_stamp: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct TreeSnapshot {
    stamp: String,
    items: Option<Vec<TreeEntry>>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct SearchQuery {
    pub query: String,
    pub kind: Option<Kind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<Kind>>,
    pub role: Option<String>,
    pub scope_id: Option<Uuid>,
    pub cursor: Option<Uuid>,
    pub limit: Option<u32>,
    #[serde(default)]
    pub include_archived: bool,
}

#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub record: Record,
    pub path: Vec<String>,
    pub excerpt: Option<String>,
    pub archived: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct RecordLocation {
    pub(crate) record: Record,
    pub(crate) path: Vec<String>,
    pub(crate) archived: bool,
}

impl RecordLocation {
    pub(crate) fn new(db: &Connection, record: Record) -> Result<Self> {
        let (path, archived) = path_titles_with_archive(db, &record)?;
        Ok(Self {
            record,
            path,
            archived,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub items: Vec<SearchHit>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HomeActivityQuery {
    #[serde(default)]
    visited_ids: Vec<Uuid>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SimilarTopicQuery {
    title: String,
    exclude_id: Option<Uuid>,
    limit: Option<u32>,
}

// Similarity is a local spelling hint, not a claim that two research questions
// are equivalent. Cap the work for unusually long names and still allow exact
// identity matching for them.
fn title_characters(value: &str) -> Option<Vec<char>> {
    let mut chars = Vec::new();
    for character in value
        .chars()
        .filter(|character| character.is_alphanumeric())
    {
        if chars.len() == 256 {
            return None;
        }
        chars.push(character);
    }
    Some(chars)
}

fn title_bigrams(chars: &[char]) -> HashMap<(char, char), usize> {
    let mut counts = HashMap::new();
    for pair in chars.windows(2) {
        *counts.entry((pair[0], pair[1])).or_insert(0) += 1;
    }
    counts
}

fn similar_title_score(
    query: &[char],
    query_pairs: &HashMap<(char, char), usize>,
    candidate: &[char],
) -> Option<f64> {
    if query.len() < 4 || candidate.len() < 4 {
        return None;
    }
    let candidate_pairs = title_bigrams(candidate);
    let shared: usize = candidate_pairs
        .iter()
        .map(|(pair, count)| count.min(query_pairs.get(pair).unwrap_or(&0)))
        .sum();
    let score = 2.0 * shared as f64 / (query.len() + candidate.len() - 2) as f64;
    (score >= 0.75).then_some(score)
}

#[derive(Serialize)]
struct ActivityItem {
    record: Record,
    path: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct HomeActivity {
    modified: Vec<ActivityItem>,
    visited: Vec<ActivityItem>,
    reference_count: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MaterialLinksQuery {
    owner_id: Uuid,
    to_types: Option<Vec<Kind>>,
    cursor: Option<Uuid>,
    limit: Option<u32>,
    #[serde(default)]
    include_archived: bool,
    #[serde(default)]
    direct_only: bool,
}

pub(crate) const MATERIAL_OWNERS: &str = "WITH research(id) AS (
    SELECT ?1
    UNION ALL
    SELECT id FROM records WHERE NOT ?3 AND kind='topic' AND scope_id=?1 AND deleted_at IS NULL
        AND (?2 OR archived_at IS NULL)
), owners(id,research_id) AS (
    SELECT id,id FROM research
    UNION ALL
    SELECT section.id,research.id FROM records section JOIN research ON section.scope_id=research.id
    WHERE NOT ?3 AND section.kind='section' AND section.deleted_at IS NULL AND (?2 OR section.archived_at IS NULL)
)";

#[derive(Serialize)]
struct MaterialLink {
    link: Record,
    to: Record,
    owner: Record,
    owner_path: Vec<String>,
    availability: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct MaterialLinksPage {
    items: Vec<MaterialLink>,
    next_cursor: Option<Uuid>,
    workspace_revision: i64,
}

impl Workspace {
    pub(crate) fn similar_topics(&self, query: SimilarTopicQuery) -> Result<Value> {
        let title = normalize(&query.title);
        if title.is_empty() {
            return Err(Error::new("INVALID_INPUT", "请输入选题名称"));
        }
        let fingerprint = title_characters(&title);
        let pairs = fingerprint.as_ref().map(|chars| title_bigrams(chars));
        let limit = query.limit.unwrap_or(8).clamp(1, 25) as usize;
        self.read(|db, _| {
            let mut statement = db.prepare(
                "SELECT id, identity_key FROM records WHERE kind='topic' AND deleted_at IS NULL AND identity_key IS NOT NULL",
            )?;
            let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
            let mut matches = Vec::new();
            for row in rows {
                let (id, candidate) = row?;
                let id = Uuid::parse_str(&id).map_err(|_| Error::new("WORKSPACE_CORRUPT", "选题 ID 无效"))?;
                if query.exclude_id == Some(id) { continue; }
                let exact = candidate == title;
                let score = if exact { Some(1.0) } else {
                    fingerprint.as_ref().zip(pairs.as_ref()).and_then(|(chars, pairs)| {
                        title_characters(&candidate).and_then(|other| similar_title_score(chars, pairs, &other))
                    })
                };
                if let Some(score) = score { matches.push((id, exact, score)); }
            }
            matches.sort_by(|left, right| right.1.cmp(&left.1)
                .then_with(|| right.2.total_cmp(&left.2)).then_with(|| left.0.cmp(&right.0)));
            let total = matches.len();
            let mut items = Vec::new();
            for (id, exact, _) in matches.into_iter().take(limit) {
                let record = require_record(db, id)?;
                let (path, archived) = path_titles_with_archive(db, &record)?;
                items.push(serde_json::json!({"record":record,"path":path,"archived":archived,
                    "match":if exact {"exact"} else {"similar"}}));
            }
            let revision: i64 = db.query_row("SELECT revision FROM workspace_meta WHERE singleton=1", [], |row| row.get(0))?;
            Ok(serde_json::json!({"items":items,"total":total,"workspace_revision":revision}))
        })
    }

    pub fn tree(&self, query: TreeQuery) -> Result<Vec<TreeEntry>> {
        self.read(|db, _| tree_entries(db, query))
    }

    pub(crate) fn tree_snapshot(&self, query: TreeSnapshotQuery) -> Result<TreeSnapshot> {
        self.read(|db, manifest| {
            let stamp = tree_stamp(db, manifest.workspace_id, query.include_archived)?;
            let items = if query.known_stamp.as_deref() == Some(stamp.as_str()) {
                None
            } else {
                Some(tree_entries(
                    db,
                    TreeQuery {
                        include_archived: query.include_archived,
                        ..Default::default()
                    },
                )?)
            };
            Ok(TreeSnapshot { stamp, items })
        })
    }

    pub fn path_titles(&self, id: Uuid) -> Result<Vec<String>> {
        self.read(|db, _| {
            let record = require_record(db, id)?;
            path_titles(db, &record)
        })
    }

    pub(crate) fn home_activity(&self, query: HomeActivityQuery) -> Result<HomeActivity> {
        const HIDDEN: &str = "WITH RECURSIVE hidden(id) AS (
            SELECT id FROM records WHERE archived_at IS NOT NULL OR deleted_at IS NOT NULL
            UNION SELECT child.id FROM records child JOIN hidden parent ON child.scope_id=parent.id
        )";
        const SURFACES: &str = "record.kind IN ('category','topic','section','reference','resource','attachment','prompt')
            AND record.id NOT IN (SELECT id FROM hidden)";
        let limit = query.limit.unwrap_or(8).clamp(1, 20);
        let visited_ids: Vec<_> = query.visited_ids.into_iter().take(40).collect();
        self.read(|db,_|{
            // A section restored with its owner belongs to the owner's activity entry.
            let modified=format!("{HIDDEN} SELECT record.id FROM records record WHERE {SURFACES}
                AND record.source <> 'builtin' AND (record.kind <> 'section' OR record.body_hash <> ?2 OR record.revision > 1)
                AND (record.kind <> 'section' OR NOT EXISTS (
                    SELECT 1 FROM change_entries child
                    JOIN change_entries owner ON owner.operation_id=child.operation_id AND owner.record_id=record.scope_id
                    WHERE child.record_id=record.id AND json_extract(child.after_json,'$.revision')=record.revision
                        AND json_extract(child.before_json,'$.deleted_at') IS NOT NULL
                        AND json_extract(child.after_json,'$.deleted_at') IS NULL
                        AND json_extract(owner.before_json,'$.deleted_at') IS NOT NULL
                        AND json_extract(owner.after_json,'$.deleted_at') IS NULL
                ))
                ORDER BY record.updated_at DESC, record.id LIMIT ?1");
            let visited=format!("{HIDDEN} SELECT record.id FROM json_each(?1) visit JOIN records record ON record.id = visit.value
                WHERE {SURFACES} GROUP BY record.id ORDER BY min(visit.key) LIMIT ?2");
            let mut recent_query=db.prepare(&modified)?;
            let mut visit_query=db.prepare(&visited)?;
            let load=|id:String|{
                let record=require_record(db,crate::diagnostics::parse_id(&id)?)?;
                Ok(ActivityItem{path:path_titles(db,&record)?,record})
            };
            let modified=recent_query.query_map(params![limit,crate::journal::digest(b"")],|row|row.get(0))?
                .map(|id|load(id?)).collect::<Result<_>>()?;
            let visited=visit_query.query_map(params![serde_json::to_string(&visited_ids)?,limit],|row|row.get(0))?
                .map(|id|load(id?)).collect::<Result<_>>()?;
            let reference_count=db.query_row(&format!("{HIDDEN} SELECT count(*) FROM records
                WHERE kind='reference' AND id NOT IN (SELECT id FROM hidden)"),[],|row|row.get(0))?;
            Ok(HomeActivity{modified,visited,reference_count})
        })
    }

    pub(crate) fn material_links(&self, query: MaterialLinksQuery) -> Result<MaterialLinksPage> {
        let supported = [Kind::Attachment, Kind::Reference, Kind::Resource];
        let types = query.to_types.as_deref().unwrap_or(&supported);
        if types.is_empty() || types.iter().any(|kind| !supported.contains(kind)) {
            return Err(Error::new("INVALID_INPUT", "请选择附件、文献或科研资源"));
        }
        self.read(|db, _| {
            let root = require_record(db, query.owner_id)?;
            let workspace_revision = db.query_row(
                "SELECT revision FROM workspace_meta WHERE singleton=1", [], |row| row.get(0),
            )?;
            if root.deleted_at.is_some() || !crate::domain::supports_attachments(root.kind)
                || (!query.direct_only && !matches!(root.kind, Kind::Category | Kind::Topic))
            {
                return Err(Error::new("INVALID_PARENT", "请选择支持资料关联的活动对象"));
            }
            let limit = query.limit.unwrap_or(100).clamp(1, 500) as usize;
            let mut select = db.prepare_cached(&format!(
                "{MATERIAL_OWNERS}
                 SELECT link.id, link.scope_id, target.id
                 FROM owners JOIN records link ON link.scope_id=owners.id AND link.kind='relation'
                 JOIN records target ON target.id=json_extract(link.fields,'$.to_id') AND target.deleted_at IS NULL
                 LEFT JOIN records folder ON folder.id=json_extract(link.fields,'$.folder_id')
                     AND folder.kind='attachment_folder' AND json_extract(folder.fields,'$.owner_id')=owners.id
                 WHERE link.deleted_at IS NULL AND (?2 OR (link.archived_at IS NULL AND target.archived_at IS NULL))
                 AND ((?4 AND target.kind='attachment' AND json_extract(link.fields,'$.relation_type')='attachment_link'
                       AND (json_extract(link.fields,'$.folder_id') IS NULL OR (folder.id IS NOT NULL AND folder.deleted_at IS NULL)))
                   OR (?5 AND target.kind='reference' AND json_extract(link.fields,'$.relation_type')='reference_link')
                   OR (?6 AND target.kind='resource' AND json_extract(link.fields,'$.relation_type')='resource_link'))
                 AND link.id > ?7 ORDER BY link.id LIMIT ?8",
            ))?;
            let rows = select.query_map(
                params![root.id.to_string(), query.include_archived, query.direct_only, types.contains(&Kind::Attachment),
                    types.contains(&Kind::Reference), types.contains(&Kind::Resource),
                    query.cursor.map(|id| id.to_string()).unwrap_or_default(), limit as i64 + 1],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
            )?.collect::<std::result::Result<Vec<_>, _>>()?;
            let mut items = Vec::with_capacity(rows.len().min(limit));
            let mut assets = HashMap::<String, String>::new();
            let mut cached = HashMap::from([(root.id.to_string(), root.clone())]);
            for (link, owner, target) in rows.iter().take(limit) {
                let link = require_record(db, crate::diagnostics::parse_id(link)?)?;
                let owner = cached_material_record(db, &mut cached, owner)?;
                let to = cached_material_record(db, &mut cached, target)?;
                let mut owner_path = vec![root.title().to_owned()];
                if owner.id != root.id && owner.kind == Kind::Section && owner.scope_id != Some(root.id) {
                    if let Some(parent) = owner.scope_id {
                        owner_path.push(cached_material_record(db, &mut cached, &parent.to_string())?.title().to_owned());
                    }
                }
                if owner.id != root.id {
                    owner_path.push(owner.title().to_owned());
                }
                let availability = if to.kind == Kind::Attachment {
                    let hash = required_string(&to.fields, "sha256")?;
                    if let Some(availability) = assets.get(hash) {
                        Some(availability.clone())
                    } else {
                        let asset = crate::assets::info_for_attachment(self, db, &to)?;
                        assets.insert(asset.sha256, asset.availability.clone());
                        Some(asset.availability)
                    }
                } else {
                    None
                };
                items.push(MaterialLink {link, to, owner, owner_path, availability});
            }
            let next_cursor = if rows.len() > limit { items.last().map(|item| item.link.id) } else { None };
            Ok(MaterialLinksPage {items, next_cursor, workspace_revision})
        })
    }

    pub fn search(&self, query: SearchQuery) -> Result<SearchResult> {
        self.read(|db, _| search_records(db, query))
    }

    pub fn rebuild_index(&self) -> Result<Value> {
        self.write_transaction(
            Uuid::new_v4(),
            &serde_json::json!({"rebuild_index": true}),
            |db, files| {
                for name in ["search_index", "reference_identifiers"] {
                    let kind: Option<String> = db.query_row(
                        "SELECT type FROM sqlite_schema WHERE name=?1 COLLATE NOCASE AND type IN ('table','view')",
                        [name], |row| row.get(0),
                    ).optional()?;
                    match kind.as_deref() {
                        Some("view") => db.execute_batch(&format!("DROP VIEW {name}"))?,
                        Some("table") => db.execute_batch(&format!("DROP TABLE {name}"))?,
                        _ => {}
                    }
                }
                db.execute_batch(
                    "CREATE TABLE search_index (
                     record_id TEXT PRIMARY KEY NOT NULL REFERENCES records(id) ON DELETE CASCADE,
                     metadata TEXT NOT NULL, body TEXT NOT NULL, body_normalized TEXT NOT NULL
                 ) STRICT;",
                )?;
                db.execute_batch(crate::records::REFERENCE_IDENTIFIERS_SQL)?;
                let mut cursor = None;
                let mut indexed = 0;
                let mut unavailable = Vec::new();
                loop {
                    let page = crate::records::record_page(
                        db,
                        RecordQuery {
                            include_archived: true,
                            cursor,
                            limit: Some(1000),
                            ..Default::default()
                        },
                    )?;
                    for record in page.items {
                        index_reference_identifiers(db, &record)?;
                        if !index_record(db, self, files, &record, true)? {
                            unavailable.push(record.id);
                        }
                        indexed += 1;
                    }
                    cursor = page.next_cursor;
                    if cursor.is_none() {
                        break;
                    }
                }
                Ok((
                    false,
                    serde_json::json!({"indexed": indexed, "unavailable_bodies": unavailable}),
                ))
            },
        )
    }
}

fn tree_stamp(db: &Connection, workspace: Uuid, include_archived: bool) -> Result<String> {
    // Compare stored rows without parsing their fields or walking the hierarchy.
    let mut hash = Sha256::new();
    hash.update(workspace.as_bytes());
    hash.update([u8::from(include_archived)]);
    let mut statement = db.prepare(&format!(
        "SELECT json_array(id,kind,scope_id,body_path,body_hash,revision,created_at,updated_at,archived_at,source), fields
         FROM records WHERE {ACTIVE_TREE_FILTER} ORDER BY id"
    ))?;
    let mut rows = statement.query([include_archived])?;
    while let Some(row) = rows.next()? {
        for column in 0..2 {
            let data = row.get_ref(column)?.as_bytes().map_err(|error| {
                Error::new("WORKSPACE_CORRUPT", "分类树记录无法读取")
                    .with_details(serde_json::json!({"reason":error.to_string()}))
            })?;
            hash.update((data.len() as u64).to_le_bytes());
            hash.update(data);
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn tree_entries(db: &Connection, query: TreeQuery) -> Result<Vec<TreeEntry>> {
    let mut stack = Vec::new();
    let mut by_parent: Option<HashMap<Option<Uuid>, Vec<Record>>> = None;
    if let Some(root) = query.root {
        let root = require_record(db, root)?;
        if !matches!(root.kind, Kind::Category | Kind::Topic) || root.deleted_at.is_some() {
            return Err(Error::new("INVALID_PARENT", "请选择活动分类、方向或选题"));
        }
        stack.push((0, root));
    } else {
        let mut roots = if query.depth.is_none() {
            let mut groups: HashMap<Option<Uuid>, Vec<Record>> = HashMap::new();
            for record in active_tree_records(db, query.include_archived)? {
                groups.entry(record.scope_id).or_default().push(record);
            }
            let roots = groups
                .remove(&None)
                .unwrap_or_default()
                .into_iter()
                .filter(|record| record.kind == Kind::Category)
                .collect();
            by_parent = Some(groups);
            roots
        } else {
            let mut roots = Vec::new();
            let mut cursor = None;
            loop {
                let page = crate::records::record_page(
                    db,
                    RecordQuery {
                        kind: Some(Kind::Category),
                        root_only: true,
                        cursor,
                        limit: Some(1000),
                        include_archived: query.include_archived,
                        ..Default::default()
                    },
                )?;
                roots.extend(page.items);
                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            roots
        };
        sort_tree_children(&mut roots);
        stack.extend(roots.into_iter().rev().map(|root| (0, root)));
    }
    let mut result = Vec::new();
    let mut visited = HashSet::new();
    while let Some((depth, record)) = stack.pop() {
        if record.archived_at.is_some() && !query.include_archived {
            continue;
        }
        if !visited.insert(record.id) {
            return Err(Error::new("WORKSPACE_CORRUPT", "分类树存在循环"));
        }
        if depth < query.depth.unwrap_or(u32::MAX) && record.kind == Kind::Category {
            let child_kind = if record.role() == "branch" {
                Kind::Category
            } else {
                Kind::Topic
            };
            let mut children = if let Some(groups) = &mut by_parent {
                groups
                    .remove(&Some(record.id))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|child| child.kind == child_kind)
                    .collect()
            } else {
                active_children(db, child_kind, record.id)?
            };
            sort_tree_children(&mut children);
            stack.extend(children.into_iter().rev().map(|child| (depth + 1, child)));
        }
        result.push(TreeEntry { depth, record });
    }
    Ok(result)
}

fn cached_material_record(
    db: &Connection,
    cache: &mut HashMap<String, Record>,
    id: &str,
) -> Result<Record> {
    if let Some(record) = cache.get(id) {
        return Ok(record.clone());
    }
    let record = require_record(db, crate::diagnostics::parse_id(id)?)?;
    cache.insert(id.to_owned(), record.clone());
    Ok(record)
}

pub(crate) fn tree_sort_order(record: &Record) -> i64 {
    record
        .fields
        .get("sort_order")
        .and_then(Value::as_i64)
        .unwrap_or_default()
}

pub(crate) fn sort_tree_children(records: &mut [Record]) {
    records.sort_by_cached_key(|record| {
        (
            tree_sort_order(record),
            normalize(record.title()),
            record.id,
        )
    });
}

pub(crate) fn path_titles(connection: &Connection, record: &Record) -> Result<Vec<String>> {
    Ok(path_titles_with_archive(connection, record)?.0)
}

pub(crate) fn path_titles_with_archive(
    connection: &Connection,
    record: &Record,
) -> Result<(Vec<String>, bool)> {
    let mut titles = vec![record.title().to_owned()];
    let mut archived = record.archived_at.is_some();
    let mut next = record.scope_id;
    let mut visited = HashSet::from([record.id]);
    while let Some(id) = next {
        if !visited.insert(id) {
            return Err(Error::new("WORKSPACE_CORRUPT", "对象路径存在循环"));
        }
        let Some(ancestor) = record_by_id(connection, id)? else {
            break;
        };
        archived |= ancestor.archived_at.is_some();
        titles.push(ancestor.title().to_owned());
        next = ancestor.scope_id;
    }
    titles.reverse();
    Ok((titles, archived))
}

pub(crate) fn search_index_available(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='search_index')
         AND (SELECT count(*) FROM pragma_table_info('search_index', 'main')
              WHERE (name='record_id' AND pk=1) OR name IN ('metadata','body','body_normalized'))=4",
        [],
        |row| row.get(0),
    )?)
}

pub(crate) fn require_search_index(db: &Connection) -> Result<()> {
    if !search_index_available(db)? {
        return Err(Error::new(
            "INDEX_UNAVAILABLE",
            "搜索索引待更新，请在设置的备份与诊断中重建",
        ));
    }
    Ok(())
}

pub(crate) fn search_index_needs_rebuild(db: &Connection) -> Result<bool> {
    if !search_index_available(db)? || !crate::records::reference_identifier_index_available(db)? {
        return Ok(true);
    }
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM records r WHERE r.deleted_at IS NULL
         AND NOT EXISTS(SELECT 1 FROM search_index i WHERE i.record_id=r.id))",
        [],
        |row| row.get(0),
    )?)
}

/// Returns whether the record has no body or its registered body was indexed.
pub(crate) fn index_record(
    db: &Connection,
    workspace: &Workspace,
    files: &FileChanges,
    record: &Record,
    refresh_body: bool,
) -> Result<bool> {
    if record.deleted_at.is_some() {
        db.execute(
            "DELETE FROM search_index WHERE record_id = ?1",
            [record.id.to_string()],
        )?;
        return Ok(true);
    }
    let metadata = [
        "title",
        "title_en",
        "display_name",
        "display_name_override",
        "original_name",
        "summary",
        "authors",
        "doi",
        "identifiers",
        "abstract",
        "publisher",
        "venue",
        "url",
        "keywords",
        "tags",
        "aliases",
        "search_terms",
        "description",
        "organization",
        "purpose",
    ]
    .iter()
    .filter_map(|field| record.fields.get(*field))
    .map(|value| {
        value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned)
    })
    .collect::<Vec<_>>()
    .join("\n");
    if refresh_body {
        let body = match record.body_path.as_deref().zip(record.body_hash.as_deref()) {
            Some((path, hash)) => match files.markdown(workspace, path) {
                Ok(body) if crate::journal::digest(body.as_bytes()) == hash => Some(body),
                Ok(_) => None,
                Err(error)
                    if matches!(error.code, "UNSAFE_PATH" | "IO_ERROR" | "PERMISSION_DENIED") =>
                {
                    None
                }
                Err(error) => return Err(error),
            },
            None => Some(String::new()),
        };
        let indexed = body.is_some();
        let body = body.as_deref().unwrap_or("");
        db.execute(
            "INSERT INTO search_index (record_id, metadata, body, body_normalized) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(record_id) DO UPDATE SET metadata=excluded.metadata, body=excluded.body,
                body_normalized=excluded.body_normalized",
            params![record.id.to_string(), normalize(&metadata), body, normalize(body)],
        )?;
        Ok(indexed)
    } else {
        db.execute(
            "INSERT INTO search_index (record_id, metadata, body, body_normalized) VALUES (?1, ?2, '', '')
             ON CONFLICT(record_id) DO UPDATE SET metadata=excluded.metadata",
            params![record.id.to_string(), normalize(&metadata)],
        )?;
        Ok(true)
    }
}

fn search_records(db: &Connection, query: SearchQuery) -> Result<SearchResult> {
    if query
        .role
        .as_deref()
        .is_some_and(|role| !matches!(role, "branch" | "direction"))
        || (query.role.is_some() && query.kind.is_some_and(|kind| kind != Kind::Category))
    {
        return Err(Error::new("INVALID_INPUT", "请选择匹配的分类角色"));
    }
    let text = normalize(&query.query);
    if text.is_empty() {
        return Ok(SearchResult {
            items: Vec::new(),
            next_cursor: None,
        });
    }
    let limit = query.limit.unwrap_or(50).clamp(1, 500) as usize;
    require_search_index(db)?;
    let mut statement = db.prepare(
        "WITH RECURSIVE scope_ids(id) AS (
             SELECT id FROM records WHERE id = ?3 AND deleted_at IS NULL
             UNION
             SELECT child.id FROM records child JOIN scope_ids parent ON child.scope_id = parent.id
             WHERE child.deleted_at IS NULL
         ), archived_tree(id) AS (
             SELECT id FROM records WHERE archived_at IS NOT NULL AND deleted_at IS NULL
             UNION
             SELECT child.id FROM records child JOIN archived_tree parent ON child.scope_id = parent.id
             WHERE child.deleted_at IS NULL
         ), scoped_materials(id) AS (
             SELECT DISTINCT target.id FROM scope_ids owner
             JOIN records link ON link.scope_id=owner.id AND link.kind='relation' AND link.deleted_at IS NULL
             JOIN records target ON target.id=json_extract(link.fields,'$.to_id') AND target.deleted_at IS NULL
                 AND target.kind=CASE json_extract(link.fields,'$.relation_type')
                     WHEN 'reference_link' THEN 'reference'
                     WHEN 'resource_link' THEN 'resource' END
             WHERE ?4 OR (link.id NOT IN (SELECT id FROM archived_tree) AND target.archived_at IS NULL)
         ), scoped_attachment_owners(id) AS (
             SELECT id FROM scope_ids
             UNION
             SELECT id FROM scoped_materials
         ), visible_attachment_links(id, target_id, display_name) AS (
             SELECT link.id, json_extract(link.fields,'$.to_id'), json_extract(link.fields,'$.display_name_override')
             FROM records link JOIN records owner ON owner.id=link.scope_id AND owner.deleted_at IS NULL
             WHERE link.kind='relation' AND link.deleted_at IS NULL
                 AND json_extract(link.fields,'$.relation_type')='attachment_link'
                 AND (?3 IS NULL OR link.scope_id IN (SELECT id FROM scoped_attachment_owners))
                 AND (?4 OR link.id NOT IN (SELECT id FROM archived_tree))
         ), matching_attachment_names(id, display_name) AS (
             SELECT link.target_id, min(link.display_name) FROM visible_attachment_links link
             JOIN search_index linked_index ON linked_index.record_id=link.id
             WHERE link.display_name IS NOT NULL AND instr(linked_index.metadata,?5)>0
             GROUP BY link.target_id
         )
         SELECT record.id, record.id IN (SELECT id FROM archived_tree),
             CASE WHEN record.kind='attachment' THEN
                 (SELECT display_name FROM matching_attachment_names WHERE id=record.id) END
         FROM search_index JOIN records AS record ON search_index.record_id = record.id
         WHERE record.deleted_at IS NULL AND (?1 IS NULL OR record.id > ?1)
             AND (?2 IS NULL OR record.kind = ?2)
             AND (?8 IS NULL OR record.kind IN (SELECT value FROM json_each(?8)))
             AND (?3 IS NULL OR record.id IN (SELECT id FROM scope_ids)
                  OR record.id IN (SELECT id FROM scoped_materials)
                  OR (record.kind='attachment' AND record.id IN (SELECT target_id FROM visible_attachment_links)))
             AND (?4 OR record.id NOT IN (SELECT id FROM archived_tree))
             AND (?7 IS NULL OR (record.kind='category' AND json_extract(record.fields,'$.role')=?7))
             AND (instr(search_index.metadata, ?5) > 0 OR instr(search_index.body_normalized, ?5) > 0
                  OR (record.kind='reference' AND instr(CAST(json_extract(record.fields,'$.year') AS TEXT),?5)>0)
                  OR (record.kind='attachment' AND record.id IN (SELECT id FROM matching_attachment_names)))
         ORDER BY record.id LIMIT ?6",
    )?;
    let matches = statement
        .query_map(
            params![
                query.cursor.map(|id| id.to_string()),
                query.kind.map(Kind::name),
                query.scope_id.map(|id| id.to_string()),
                query.include_archived,
                text,
                (limit + 1) as i64,
                query.role,
                query
                    .kinds
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let has_more = matches.len() > limit;
    // Fetch the original Markdown only for displayed rows whose normalized body matched.
    let mut bodies = db.prepare(
        "SELECT body FROM search_index WHERE record_id = ?1 AND instr(body_normalized, ?2) > 0",
    )?;
    let mut items = Vec::with_capacity(matches.len().min(limit));
    for (raw_id, archived, attachment_name) in matches.into_iter().take(limit) {
        let id = Uuid::parse_str(&raw_id)
            .map_err(|_| Error::new("WORKSPACE_CORRUPT", "索引对象 ID 无效"))?;
        let record = require_record(db, id)?;
        let path = path_titles(db, &record)?;
        let mut body_rows = bodies.query(params![raw_id, text])?;
        let excerpt = if let Some(row) = body_rows.next()? {
            let body = row.get_ref(0)?.as_str().map_err(|_| {
                Error::new("WORKSPACE_CORRUPT", "搜索索引中的正文不是有效的 UTF-8 文本")
            })?;
            search_excerpt(body, query.query.trim(), &text)
        } else {
            attachment_name
        };
        items.push(SearchHit {
            record,
            path,
            excerpt,
            archived,
        });
    }
    let next_cursor = has_more
        .then(|| items.last().map(|hit| hit.record.id))
        .flatten();
    Ok(SearchResult { items, next_cursor })
}

fn search_excerpt(body: &str, query: &str, normalized: &str) -> Option<String> {
    const WINDOW: usize = 160;
    for line in body.lines() {
        let folded = normalize(line);
        let Some(hit) = folded.find(normalized) else {
            continue;
        };
        if line.chars().take(WINDOW + 1).count() <= WINDOW {
            return Some(line.to_owned());
        }
        let (line, hit) = line
            .find(query)
            .map_or((folded.as_str(), hit), |offset| (line, offset));
        let start = line[..hit]
            .char_indices()
            .rev()
            .nth(39)
            .map_or(0, |(index, _)| index);
        let end = line[start..]
            .char_indices()
            .nth(WINDOW)
            .map_or(line.len(), |(index, _)| start + index);
        let mut excerpt = String::new();
        if start > 0 {
            excerpt.push('…');
        }
        excerpt.push_str(&line[start..end]);
        if end < line.len() {
            excerpt.push('…');
        }
        return Some(excerpt);
    }
    None
}

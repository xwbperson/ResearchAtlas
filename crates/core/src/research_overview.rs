use crate::evaluation::{comparison_template, current_evaluation, evaluation_summary};
use crate::journal::digest;
use crate::queries::MATERIAL_OWNERS;
use crate::records::{active_children, describe_markdown, require_record};
use crate::{Error, Kind, Record, Result, Workspace};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

impl Workspace {
    pub(crate) fn research_overview(&self, id: Uuid, archived: bool) -> Result<Value> {
        self.read(|db, _| {
            let owner = require_record(db, id)?;
            if !matches!(owner.kind, Kind::Category | Kind::Topic) || owner.deleted_at.is_some() {
                return Err(Error::new("INVALID_INPUT", "请选择活动分类、方向或选题"));
            }
            let (directions, topics): (i64, i64) = db.query_row(
                "WITH RECURSIVE descendants(id,kind,role) AS (
                    SELECT id,kind,json_extract(fields,'$.role') FROM records WHERE id=?1
                    UNION SELECT child.id,child.kind,json_extract(child.fields,'$.role')
                    FROM records child JOIN descendants ON child.scope_id=descendants.id
                    WHERE child.kind IN ('category','topic') AND child.deleted_at IS NULL AND (?2 OR child.archived_at IS NULL)
                ) SELECT count(*) FILTER (WHERE kind='category' AND role='direction'),count(*) FILTER (WHERE kind='topic')
                  FROM descendants WHERE id<>?1",
                params![id.to_string(), archived], |row| Ok((row.get(0)?,row.get(1)?)),
            )?;
            let (references, resources, attachments): (i64, i64, i64)=db.query_row(
                "SELECT count(DISTINCT target.id) FILTER (WHERE target.kind='reference'),
                        count(DISTINCT target.id) FILTER (WHERE target.kind='resource'),
                        count(DISTINCT target.id) FILTER (WHERE target.kind='attachment')
                 FROM records link JOIN records target ON target.id=json_extract(link.fields,'$.to_id')
                 LEFT JOIN records folder ON folder.id=json_extract(link.fields,'$.folder_id')
                 WHERE link.kind='relation' AND link.scope_id=?1 AND link.deleted_at IS NULL AND target.deleted_at IS NULL
                   AND (?2 OR (link.archived_at IS NULL AND target.archived_at IS NULL))
                   AND (json_extract(link.fields,'$.relation_type') IN ('reference_link','resource_link')
                     OR (json_extract(link.fields,'$.relation_type')='attachment_link' AND
                         (json_extract(link.fields,'$.folder_id') IS NULL OR (folder.id IS NOT NULL AND folder.deleted_at IS NULL))))",
                params![id.to_string(), archived], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
            )?;
            let mut child_scores=Vec::new();
            let mut child_reference_counts = BTreeMap::new();
            let mut reference_total = references;
            if matches!(owner.role(), "direction" | "topic") {
                let mut reference_counts = db.prepare_cached(&format!(
                    "{MATERIAL_OWNERS}, scoped_references(research_id, reference_id) AS MATERIALIZED (
                         SELECT DISTINCT owners.research_id, reference.id
                         FROM owners
                         JOIN records link ON link.scope_id=owners.id AND link.kind='relation'
                         JOIN records reference ON reference.id=json_extract(link.fields,'$.to_id')
                         WHERE link.deleted_at IS NULL AND json_extract(link.fields,'$.relation_type')='reference_link'
                           AND reference.kind='reference' AND reference.deleted_at IS NULL
                           AND (?2 OR (link.archived_at IS NULL AND reference.archived_at IS NULL))
                     )
                     SELECT NULL, count(DISTINCT reference_id) FROM scoped_references
                     UNION ALL
                     SELECT research_id, count(*) FROM scoped_references
                         WHERE research_id<>?1 GROUP BY research_id"
                ))?;
                for result in reference_counts.query_map(params![id.to_string(), archived, false], |row| {
                    Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)?))
                })? {
                    let (owner_id, count) = result?;
                    if let Some(owner_id) = owner_id {
                        child_reference_counts.insert(owner_id, count);
                    } else {
                        reference_total = count;
                    }
                }
            }
            if owner.role()=="direction" {
                let mut scored_topics = db.prepare_cached(
                    "SELECT id FROM records WHERE kind='topic' AND scope_id=?1 AND deleted_at IS NULL
                     AND (?2 OR archived_at IS NULL) AND json_extract(fields,'$.current_evaluation_id') IS NOT NULL
                     ORDER BY id",
                )?;
                let ids = scored_topics.query_map(params![id.to_string(), archived], |row| row.get::<_, String>(0))?;
                for child in ids {
                    let child = require_record(db, crate::diagnostics::parse_id(&child?)?)?;
                    if let Some(mut score)=score(db,&child)? {
                        score["id"]=json!(child.id);
                        child_scores.push(score);
                    }
                }
            }
            let keys:&[&str]=match owner.role(){
                "topic"=>&["hypotheses","novelty","gaps","feasibility"],
                "direction"=>&["overview","questions","frontier","gaps","synthesis"],
                _=>&["overview","foundations","state_of_art"],
            };
            let sections=active_children(db,Kind::Section,id)?;
            let summaries=keys.iter().filter_map(|key|sections.iter().find(|section|{
                section.fields.get("key").and_then(Value::as_str)==Some(*key)
                    && section.fields.get("personal")!=Some(&Value::Bool(true))
                    && (archived||section.archived_at.is_none())
            })).map(|section|{
                let (state,preview)=match describe_markdown(self,section.clone()) {
                    Ok(body)=>(body.state,body.body.as_deref().map(excerpt).unwrap_or_default()),
                    Err(_)=>("unreadable",String::new()),
                };
                json!({"id":section.id,"title":section.title(),"state":state,"excerpt":preview,
                    "verification_status":section.fields.get("verification_status").and_then(Value::as_str).unwrap_or("unverified")})
            }).collect::<Vec<_>>();
            let has_evaluation_history: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM records WHERE scope_id=?1 AND kind='evaluation' AND deleted_at IS NULL)",
                [id.to_string()], |row| row.get(0),
            )?;
            Ok(json!({"directions":directions,"topics":topics,"references":references,"reference_total":reference_total,"resources":resources,
                "attachments":attachments,"current":score(db,&owner)?,"child_scores":child_scores,
                "child_reference_counts":child_reference_counts,"has_evaluation_history":has_evaluation_history,"summaries":summaries}))
        })
    }
}

fn score(db: &Connection, owner: &Record) -> Result<Option<Value>> {
    let Some(item) = current_evaluation(db, owner)? else {
        return Ok(None);
    };
    let snapshot = &item.fields["template_snapshot"];
    let template_key = digest(&serde_json::to_vec(&comparison_template(&item.fields)?)?);
    let summary = evaluation_summary(&item.fields)?;
    let values: BTreeMap<&str, f64> = item.fields["scores"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|score| Some((score["dimension_key"].as_str()?, score["value"].as_f64()?)))
        .collect();
    let dimensions: Vec<_> = snapshot["dimensions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|dimension| {
            let key = dimension["key"].as_str()?;
            Some(json!({"key":key,"title":dimension["title"],"value":values.get(key)}))
        })
        .collect();
    Ok(Some(
        json!({"summary":summary,"template_key":template_key,"dimensions":dimensions,
        "template_title":snapshot.get("title"),"template_version":snapshot.get("version"),
        "verification_status":item.fields.get("verification_status").and_then(Value::as_str).unwrap_or("unverified")}),
    ))
}

fn excerpt(body: &str) -> String {
    const LIMIT: usize = 260;
    let mut collected = String::new();
    let mut code_block = false;
    for event in Parser::new_ext(body, Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::CodeBlock(_)) => code_block = true,
            Event::End(TagEnd::CodeBlock) => code_block = false,
            Event::Text(text) | Event::Code(text) if !code_block => {
                collected.push_str(&text);
                collected.push(' ');
            }
            _ => {}
        }
        if collected.len() > LIMIT * 4 {
            break;
        }
    }
    let plain = collected.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut characters = plain.chars();
    let mut result: String = characters.by_ref().take(LIMIT).collect();
    if characters.next().is_some() {
        result.push('…');
    }
    result
}

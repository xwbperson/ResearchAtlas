use crate::batch::{Editor, ensure_active};
use crate::records::{
    active_children, describe_markdown, field_id, invalid_field, record_by_id, require_record,
};
use crate::templates::{Template, template_by_version};
use crate::{Error, Fields, Kind, Record, Result, Workspace};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Dimension {
    key: String,
    title: String,
    min: f64,
    max: f64,
    direction: Direction,
    weight: f64,
    anchors: Value,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    HigherBetter,
    LowerBetter,
}

impl Dimension {
    fn normalized(&self, score: f64) -> f64 {
        let range = self.max - self.min;
        match self.direction {
            Direction::HigherBetter => (score - self.min) / range,
            Direction::LowerBetter => (self.max - score) / range,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Score {
    dimension_key: String,
    value: Option<f64>,
    #[serde(default)]
    evidence_reference_ids: Vec<Uuid>,
    #[serde(default, rename = "reason")]
    _reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ScoreSummary {
    pub score: Option<f64>,
    pub partial_score: Option<f64>,
    pub coverage: f64,
    pub missing_dimensions: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EvaluationHistoryQuery {
    owner_id: Uuid,
    cursor: Option<Uuid>,
    limit: Option<u32>,
}

pub(crate) fn dimension_values(value: &Value) -> Result<Vec<Dimension>> {
    let dimensions: Vec<Dimension> = serde_json::from_value(value.clone())
        .map_err(|_| invalid_field("dimensions", "评分维度的定义不完整"))?;
    let mut keys = HashSet::new();
    let mut total = 0.0;
    for dimension in &dimensions {
        if dimension.key.trim().is_empty()
            || dimension.title.trim().is_empty()
            || !keys.insert(&dimension.key)
            || !dimension.min.is_finite()
            || !dimension.max.is_finite()
            || dimension.max <= dimension.min
            || !(dimension.max - dimension.min).is_finite()
            || !dimension.weight.is_finite()
            || dimension.weight < 0.0
            || !dimension
                .anchors
                .as_object()
                .is_some_and(|anchors| anchors.values().all(Value::is_string))
        {
            return Err(invalid_field("dimensions", "维度键、范围、权重或锚点无效"));
        }
        total += dimension.weight;
    }
    if !total.is_finite() || total <= 0.0 {
        return Err(invalid_field("dimensions", "评分模板需要正的有效总权重"));
    }
    Ok(dimensions)
}

fn scores_and_summary(fields: &Fields) -> Result<(Vec<Score>, ScoreSummary, Vec<Dimension>)> {
    let snapshot = fields
        .get("template_snapshot")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid_field("template_snapshot", "评分记录须携带模板快照"))?;
    if snapshot
        .get("title")
        .and_then(Value::as_str)
        .is_none_or(|name| name.trim().is_empty())
        || snapshot
            .get("version")
            .and_then(Value::as_u64)
            .is_none_or(|version| !(1..=u32::MAX as u64).contains(&version))
    {
        return Err(invalid_field(
            "template_snapshot",
            "评分模板快照名称或版本无效",
        ));
    }
    field_id(snapshot, "template_id")?;
    let dimensions = dimension_values(snapshot.get("dimensions").unwrap_or(&Value::Null))?;
    let scores = read_scores(fields)?;
    let mut score_by_key = HashMap::new();
    for score in &scores {
        if score_by_key
            .insert(score.dimension_key.as_str(), score.value)
            .is_some()
            || !dimensions
                .iter()
                .any(|dimension| dimension.key == score.dimension_key)
        {
            return Err(invalid_field("scores", "评分维度未知或重复"));
        }
    }
    let total: f64 = dimensions.iter().map(|dimension| dimension.weight).sum();
    let mut available = 0.0;
    let mut weighted = 0.0;
    let mut missing = Vec::new();
    for dimension in &dimensions {
        if let Some(score) = score_by_key.get(dimension.key.as_str()).copied().flatten() {
            if !score.is_finite() || score < dimension.min || score > dimension.max {
                return Err(invalid_field("scores", "分数超出维度范围"));
            }
            let scaled = dimension.normalized(score);
            weighted += (dimension.weight / total) * scaled;
            available += dimension.weight / total;
        } else if dimension.weight > 0.0 {
            missing.push(dimension.key.clone());
        }
    }
    let complete = missing.is_empty();
    let summary = ScoreSummary {
        score: complete.then_some(10.0 * weighted),
        partial_score: (!complete && available > 0.0).then(|| 10.0 * (weighted / available)),
        coverage: if complete {
            1.0
        } else {
            available.clamp(0.0, 1.0)
        },
        missing_dimensions: missing,
    };
    Ok((scores, summary, dimensions))
}

pub(crate) fn evaluation_summary(fields: &Fields) -> Result<ScoreSummary> {
    scores_and_summary(fields).map(|(_, summary, _)| summary)
}

pub(crate) fn current_evaluation(db: &Connection, owner: &Record) -> Result<Option<Record>> {
    let Some(id) = owner.identifier("current_evaluation_id")? else {
        return Ok(None);
    };
    let evaluation = require_record(db, id)?;
    if evaluation.kind != Kind::Evaluation
        || evaluation.scope_id != Some(owner.id)
        || evaluation.deleted_at.is_some()
    {
        return Err(Error::new(
            "INVALID_EVALUATION",
            "当前评估指针和研究对象不一致",
        ));
    }
    Ok(Some(evaluation))
}

pub(crate) fn comparison_template(fields: &Fields) -> Result<Value> {
    let snapshot = fields
        .get("template_snapshot")
        .ok_or_else(|| invalid_field("template_snapshot", "评估缺少原始模板快照"))?;
    Ok(json!([
        snapshot.get("template_id"),
        snapshot.get("version"),
        snapshot.get("dimensions")
    ]))
}

fn read_scores(fields: &Fields) -> Result<Vec<Score>> {
    serde_json::from_value(fields.get("scores").cloned().unwrap_or(Value::Null))
        .map_err(|_| invalid_field("scores", "评分数组无效"))
}

pub(crate) fn score_evidence_references(fields: &Fields) -> Result<impl Iterator<Item = Uuid>> {
    Ok(read_scores(fields)?
        .into_iter()
        .flat_map(|score| score.evidence_reference_ids))
}

fn evidence_titles(db: &Connection, evaluation: &Record) -> Result<HashMap<Uuid, String>> {
    let ids = score_evidence_references(&evaluation.fields)?.collect::<HashSet<_>>();
    let mut titles = HashMap::new();
    for id in ids {
        if let Some(reference) = record_by_id(db, id)?
            .filter(|record| record.kind == Kind::Reference && record.deleted_at.is_none())
        {
            titles.insert(id, reference.title().to_owned());
        }
    }
    Ok(titles)
}

fn evaluation_row(record: Record) -> Result<Value> {
    let summary = evaluation_summary(&record.fields)?;
    Ok(json!({"record":record,"summary":summary}))
}

pub(crate) fn validate_evaluation(db: &Connection, fields: &Fields) -> Result<()> {
    let (scores, _, _) = scores_and_summary(fields)?;
    for score in scores {
        for reference in score.evidence_reference_ids {
            let record = require_record(db, reference)?;
            if record.kind != Kind::Reference || record.deleted_at.is_some() {
                return Err(invalid_field("scores", "评分依据须指向有效文献"));
            }
        }
    }
    let template = field_id(fields, "template_id")?;
    let version = fields.get("template_version").and_then(Value::as_u64);
    match (template, version) {
        (None, None) => {}
        (Some(template), Some(version)) => {
            let template = template_by_version(db, template, version as u32)?
                .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "评分绑定版本不存在"))?;
            let role = fields
                .get("owner_role_at_evaluation")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if template.kind != "score"
                || !template.applicable_to.iter().any(|item| item == role)
                || template.definition.get("dimensions")
                    != fields["template_snapshot"].get("dimensions")
            {
                return Err(Error::new(
                    "INVALID_TEMPLATE",
                    "本地评分模板与评分快照的定义或适用对象不同",
                ));
            }
        }
        _ => {
            return Err(Error::new(
                "INVALID_TEMPLATE",
                "评分绑定需一并给出模板 ID 和版本",
            ));
        }
    }
    if let Some(previous) = field_id(fields, "supersedes_id")? {
        let record = require_record(db, previous)?;
        if record.kind != Kind::Evaluation || record.scope_id != field_id(fields, "owner_id")? {
            return Err(invalid_field("supersedes_id", "历史评估需属于同一研究对象"));
        }
    }
    Ok(())
}

pub(crate) fn set_current(
    editor: &mut Editor<'_>,
    mut owner: Record,
    evaluation: Option<Uuid>,
) -> Result<Record> {
    ensure_active(&owner)?;
    if !matches!(owner.role(), "direction" | "topic") {
        return Err(Error::new(
            "INVALID_EVALUATION",
            "只有方向和具体选题可以采用评估",
        ));
    }
    if let Some(id) = evaluation {
        let item = require_record(editor.db, id)?;
        if item.kind != Kind::Evaluation
            || item.scope_id != Some(owner.id)
            || item.deleted_at.is_some()
            || item
                .fields
                .get("owner_role_at_evaluation")
                .and_then(Value::as_str)
                != Some(owner.role())
        {
            return Err(Error::new(
                "INVALID_EVALUATION",
                "评估记录不属于当前研究对象",
            ));
        }
    }
    owner
        .fields
        .insert("current_evaluation_id".into(), json!(evaluation));
    editor.save(owner, false)
}

pub(crate) fn score_snapshot(template: &Template) -> Value {
    json!({
        "title": template.title, "template_id": template.id, "version": template.version,
        "dimensions": template.definition["dimensions"],
    })
}

fn comparison_owners(db: &Connection, ids: &[Uuid]) -> Result<Vec<Record>> {
    if ids.is_empty() || ids.len() > 50 {
        return Err(Error::new(
            "INVALID_INPUT",
            "请提供 1 至 50 个同层级研究对象",
        ));
    }
    let mut seen = HashSet::new();
    let mut owners: Vec<Record> = Vec::new();
    for &id in ids {
        if !seen.insert(id) {
            continue;
        }
        let owner = require_record(db, id)?;
        ensure_active(&owner)?;
        if !matches!(owner.role(), "direction" | "topic")
            || owners
                .first()
                .is_some_and(|first| first.role() != owner.role())
        {
            return Err(Error::new("INVALID_EVALUATION", "方向和具体选题应分别比较"));
        }
        owners.push(owner);
    }
    Ok(owners)
}

fn workspace_revision(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT revision FROM workspace_meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?)
}

#[derive(Serialize)]
struct RankEvent {
    revision: i64,
    changed_at: String,
}

fn rank_events(db: &Connection, owners: &[Record]) -> Result<Vec<RankEvent>> {
    let parameters = vec!["?"; owners.len()].join(",");
    let mut statement = db.prepare(&format!(
        "SELECT DISTINCT json_extract(op.result_json,'$.workspace_revision') AS revision, op.committed_at
         FROM change_entries entry JOIN committed_operations op USING(operation_id)
         WHERE entry.record_id IN ({parameters})
           AND json_extract(entry.before_json,'$.fields.current_evaluation_id')
               IS NOT json_extract(entry.after_json,'$.fields.current_evaluation_id')
         ORDER BY revision DESC LIMIT 20"
    ))?;
    let rows = statement.query_map(
        params_from_iter(owners.iter().map(|row| row.id.to_string())),
        |row| {
            Ok(RankEvent {
                revision: row.get(0)?,
                changed_at: row.get(1)?,
            })
        },
    )?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

fn record_before(db: &Connection, id: Uuid, revision: i64) -> Result<Option<Record>> {
    let snapshot: Option<Option<String>> = db.query_row(
        "SELECT entry.before_json FROM change_entries entry JOIN committed_operations op USING(operation_id)
         WHERE entry.record_id=?1 AND json_extract(op.result_json,'$.workspace_revision') >= ?2
         ORDER BY json_extract(op.result_json,'$.workspace_revision') ASC LIMIT 1",
        (id.to_string(), revision), |row| row.get(0),
    ).optional()?;
    match snapshot {
        Some(snapshot) => Ok(snapshot.as_deref().map(serde_json::from_str).transpose()?),
        None => record_by_id(db, id),
    }
}

fn historical_score(
    db: &Connection,
    owner: &Record,
    revision: i64,
    template: &Value,
) -> Result<Option<f64>> {
    let Some(previous) = record_before(db, owner.id, revision)?
        .filter(|row| row.deleted_at.is_none() && row.role() == owner.role())
    else {
        return Ok(None);
    };
    let Some(id) = previous.identifier("current_evaluation_id")? else {
        return Ok(None);
    };
    let Some(evaluation) = record_before(db, id, revision)?.filter(|row| {
        row.kind == Kind::Evaluation && row.scope_id == Some(owner.id) && row.deleted_at.is_none()
    }) else {
        return Ok(None);
    };
    if comparison_template(&evaluation.fields)? != *template {
        return Ok(None);
    }
    Ok(evaluation_summary(&evaluation.fields)?.score)
}

fn ranks(mut scores: Vec<(Uuid, f64)>) -> HashMap<Uuid, usize> {
    scores.sort_by(|left, right| right.1.total_cmp(&left.1).then(left.0.cmp(&right.0)));
    let mut previous = None;
    let mut rank = 0;
    scores
        .into_iter()
        .enumerate()
        .map(|(index, (id, score))| {
            if previous != Some(score) {
                rank = index + 1;
                previous = Some(score);
            }
            (id, rank)
        })
        .collect()
}

impl Workspace {
    pub fn evaluation_score(&self, id: Uuid) -> Result<ScoreSummary> {
        self.read(|db, _| {
            let record = require_record(db, id)?;
            if record.kind != Kind::Evaluation {
                return Err(Error::new("INVALID_EVALUATION", "请选择评估记录"));
            }
            evaluation_summary(&record.fields)
        })
    }

    pub(crate) fn evaluation_history(&self, query: EvaluationHistoryQuery) -> Result<Value> {
        self.read(|db, _| {
            let owner = require_record(db, query.owner_id)?;
            ensure_active(&owner)?;
            if !matches!(owner.kind, Kind::Category | Kind::Topic) {
                return Err(Error::new("INVALID_EVALUATION", "请选择分类、方向或具体选题"));
            }
            let cursor = query.cursor.map(|id| require_record(db,id)).transpose()?;
            if cursor.as_ref().is_some_and(|row|row.kind!=Kind::Evaluation||row.scope_id!=Some(owner.id)) {
                return Err(Error::new("INVALID_INPUT", "评估历史游标不属于当前对象"));
            }
            let limit = query.limit.unwrap_or(25).clamp(1, 100) as usize;
            let mut statement = db.prepare(
                "SELECT id FROM records WHERE kind='evaluation' AND scope_id=?1 AND deleted_at IS NULL
                   AND (?2 IS NULL OR (created_at,id)<(?2,?3))
                 ORDER BY created_at DESC,id DESC LIMIT ?4",
            )?;
            let ids = statement.query_map(
                params![owner.id.to_string(),cursor.as_ref().map(|row|row.created_at.as_str()),
                    query.cursor.map(|id|id.to_string()),(limit+1) as i64],
                |row|row.get::<_,String>(0),
            )?.collect::<std::result::Result<Vec<_>,_>>()?;
            let rows=ids.iter().take(limit).map(|id| {
                let id=Uuid::parse_str(id).map_err(|_|Error::new("WORKSPACE_CORRUPT","评估 ID 无效"))?;
                evaluation_row(require_record(db,id)?)
            }).collect::<Result<Vec<_>>>()?;
            let current=current_evaluation(db,&owner)?.map(evaluation_row).transpose()?;
            let next_cursor=if ids.len()>limit {ids.get(limit-1)} else {None};
            Ok(json!({"items":rows,"next_cursor":next_cursor,"current":current}))
        })
    }

    pub(crate) fn evaluation_detail(&self, id: Uuid) -> Result<Value> {
        self.read(|db, _| {
            let record = require_record(db, id)?;
            if record.kind != Kind::Evaluation || record.deleted_at.is_some() {
                return Err(Error::new("INVALID_EVALUATION", "请选择可用的评估记录"));
            }
            let references = evidence_titles(db, &record)?;
            let mut row = evaluation_row(record)?;
            row["evidence_references"] = json!(references);
            Ok(row)
        })
    }

    pub fn compare_evaluations(&self, ids: &[Uuid]) -> Result<Value> {
        self.read(|db, _| {
            let owners = comparison_owners(db, ids)?;
            let role = owners[0].role().to_owned();
            let mut template_type: Option<Value> = None;
            let mut comparable = true;
            let mut results = Vec::new();
            for owner in owners {
                let evaluation = current_evaluation(db, &owner)?;
                let mut chart_dimensions = serde_json::Map::new();
                let score = if let Some(item) = &evaluation {
                    let key = comparison_template(&item.fields)?;
                    if let Some(existing) = &template_type {
                        comparable &= existing == &key;
                    } else {
                        template_type = Some(key);
                    }
                    let (scores, summary, dimensions) = scores_and_summary(&item.fields)?;
                    let values: HashMap<_, _> = scores.into_iter().filter_map(|score| {
                        score.value.map(|value| (score.dimension_key, value))
                    }).collect();
                    for dimension in dimensions {
                        if let Some(&value) = values.get(&dimension.key) {
                            let normalized = 10.0 * dimension.normalized(value);
                            chart_dimensions.insert(dimension.key, json!({"raw":value,"normalized":normalized}));
                        }
                    }
                    Some(summary)
                } else {
                    None
                };
                let references = evaluation.as_ref().map(|item|evidence_titles(db,item)).transpose()?.unwrap_or_default();
                let mut sections = Vec::new();
                for section in active_children(db, Kind::Section, owner.id)? {
                    let Some(key @ ("requirements" | "feasibility" | "gaps" | "risks")) =
                        section.fields.get("key").and_then(Value::as_str)
                    else {
                        continue;
                    };
                    if section.fields.get("personal") == Some(&Value::Bool(true)) {
                        continue;
                    }
                    let key = key.to_owned();
                    let Ok(markdown) = describe_markdown(self, section) else {
                        continue;
                    };
                    if markdown.state != "available" {
                        continue;
                    }
                    let Some(body) = markdown
                        .body
                        .as_deref()
                        .map(str::trim)
                        .filter(|body| !body.is_empty())
                    else {
                        continue;
                    };
                    let mut chars = body.chars();
                    let mut excerpt: String = chars.by_ref().take(360).collect();
                    if chars.next().is_some() {
                        excerpt.push('…');
                    }
                    sections.push(json!({"id":markdown.record.id,"key":key,"excerpt":excerpt}));
                }
                let path = crate::queries::path_titles(db, &owner)?;
                results.push(
                    json!({"owner":owner,"path":path,"evaluation":evaluation,"summary":score,
                    "evidence_references":references,"sections":sections,"chart_dimensions":chart_dimensions}),
                );
            }
            Ok(json!({"role":role,"comparable":comparable,"items":results,"workspace_revision":workspace_revision(db)?}))
        })
    }

    pub fn evaluation_rank_changes(
        &self,
        ids: &[Uuid],
        baseline: Option<i64>,
        expect_revision: Option<i64>,
    ) -> Result<Value> {
        self.read(|db, _| {
            let revision = workspace_revision(db)?;
            if expect_revision.is_some_and(|expected| expected != revision) {
                return Err(Error::new("PLAN_STALE", "工作区已更新，请重新打开比较"));
            }
            let owners = comparison_owners(db, ids)?;
            let mut template = None;
            let mut current = HashMap::new();
            for owner in &owners {
                let Some(evaluation) = current_evaluation(db, owner)? else { continue; };
                let key = comparison_template(&evaluation.fields)?;
                if template.as_ref().is_some_and(|first| first != &key) {
                    return Ok(json!({"comparable":false,"events":[],"rows":[],"cohort_size":0,"workspace_revision":revision}));
                }
                template = Some(key);
                if let Some(score) = evaluation_summary(&evaluation.fields)?.score {
                    current.insert(owner.id, score);
                }
            }
            let events = rank_events(db, &owners)?;
            let selected = match baseline {
                Some(baseline) if events.iter().any(|event| event.revision == baseline) => Some(baseline),
                Some(_) => return Err(Error::new("INVALID_INPUT", "此评分变更批次不在当前比较的历史范围内")),
                None => events.first().map(|event| event.revision),
            };
            let mut before = HashMap::new();
            if let (Some(baseline), Some(template)) = (selected, template.as_ref()) {
                for owner in &owners {
                    if let Some(score) = historical_score(db, owner, baseline, template)? {
                        before.insert(owner.id, score);
                    }
                }
            }
            let cohort: Vec<_> = current.iter().filter_map(|(&id,&score)| before.get(&id)
                .map(|&old| (id, old, score))).collect();
            let (before_ranks, current_ranks) = if cohort.len() >= 2 {
                (ranks(cohort.iter().map(|&(id, old, _)| (id, old)).collect()),
                 ranks(cohort.iter().map(|&(id, _, score)| (id, score)).collect()))
            } else {
                (HashMap::new(), HashMap::new())
            };
            let rows: Vec<Value> = owners.iter().map(|owner| json!({
                "owner_id":owner.id,"before_score":before.get(&owner.id),"current_score":current.get(&owner.id),
                "before_rank":before_ranks.get(&owner.id),"current_rank":current_ranks.get(&owner.id),
            })).collect();
            Ok(json!({"comparable":true,"events":events,"baseline":selected,"rows":rows,
                "cohort_size":cohort.len(),"workspace_revision":revision}))
        })
    }

    pub fn evaluation_overview(&self, role: &str) -> Result<Value> {
        self.evaluation_overview_for(role, None)
    }

    pub(crate) fn evaluation_overview_for(
        &self,
        role: &str,
        owner_ids: Option<&[Uuid]>,
    ) -> Result<Value> {
        let kind = match role {
            "direction" => Kind::Category,
            "topic" => Kind::Topic,
            _ => return Err(Error::new("INVALID_INPUT", "请选择方向或选题评分")),
        };
        let owners = owner_ids.map(serde_json::to_string).transpose()?;
        let owner_filter = if owners.is_some() {
            "AND owner.id IN (SELECT value FROM json_each(?2))"
        } else {
            ""
        };
        self.read(|db, _| {
            let mut statement = db.prepare(&format!(
                "SELECT owner.id, selected.fields
                 FROM records owner
                 LEFT JOIN records selected ON selected.id=json_extract(owner.fields,'$.current_evaluation_id')
                     AND selected.kind='evaluation' AND selected.scope_id=owner.id AND selected.deleted_at IS NULL
                 WHERE owner.kind=?1 AND owner.deleted_at IS NULL
                     AND (?1<>'category' OR json_extract(owner.fields,'$.role')='direction')
                     AND json_type(owner.fields,'$.current_evaluation_id')<>'null'
                    {owner_filter}
                 ORDER BY owner.id",
            ))?;
            let mut rows = statement.query(params_from_iter(
                std::iter::once(kind.name()).chain(owners.as_deref()),
            ))?;
            let mut current = Vec::new();
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let fields: Fields = if let Some(stored) = row.get::<_, Option<String>>(1)? {
                    serde_json::from_str(&stored)?
                } else {
                    // Keep the normal pointer validation for unusual UUID spellings and broken references.
                    let owner_id = Uuid::parse_str(&id).map_err(|_| {
                        Error::new("WORKSPACE_CORRUPT", "研究对象身份无效")
                    })?;
                    let owner = require_record(db, owner_id)?;
                    let Some(evaluation) = current_evaluation(db, &owner)? else { continue };
                    evaluation.fields
                };
                let template = &fields["template_snapshot"];
                let key = crate::journal::digest(&serde_json::to_vec(&comparison_template(&fields)?)?);
                current.push(json!({"id": id, "summary": evaluation_summary(&fields)?,
                    "verification_status": fields.get("verification_status").and_then(Value::as_str).unwrap_or("unverified"),
                    "template_key": key, "template_title": template.get("title"), "template_version": template.get("version")}));
            }
            Ok(json!(current))
        })
    }

    pub fn select_evaluation(
        &self,
        operation: Uuid,
        owner: Uuid,
        expect_revision: i64,
        evaluation: Option<Uuid>,
    ) -> Result<Value> {
        self.write_transaction(
            operation,
            &json!({"set_current": [owner, expect_revision, evaluation]}),
            |db, files| {
                let mut editor = Editor::new(self, db, files, operation, "manual");
                let owner = editor.check_baseline(owner, expect_revision)?;
                let result = set_current(&mut editor, owner, evaluation)?;
                let changes = editor.finish()?;
                Ok((
                    !changes.is_empty(),
                    json!({"owner": result, "changes": changes}),
                ))
            },
        )
    }
}

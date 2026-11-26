use crate::batch::{Editor, ensure_active};
use crate::records::{
    active_children, describe_markdown, field_id, invalid_field, record_by_id, require_record,
};
use crate::templates::{Template, template_by_version};
use crate::{Error, Fields, Kind, Record, Result, Workspace};
use rusqlite::Connection;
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

fn scores_and_summary(fields: &Fields) -> Result<(Vec<Score>, ScoreSummary)> {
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
            let range = dimension.max - dimension.min;
            let scaled = match dimension.direction {
                Direction::HigherBetter => (score - dimension.min) / range,
                Direction::LowerBetter => (dimension.max - score) / range,
            };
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
    Ok((scores, summary))
}

pub(crate) fn evaluation_summary(fields: &Fields) -> Result<ScoreSummary> {
    scores_and_summary(fields).map(|(_, summary)| summary)
}

fn current_evaluation(db: &Connection, owner: &Record) -> Result<Option<Record>> {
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

fn comparison_template(evaluation: &Record) -> Result<Value> {
    let snapshot = evaluation
        .fields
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

pub(crate) fn validate_evaluation(db: &Connection, fields: &Fields) -> Result<()> {
    let (scores, _) = scores_and_summary(fields)?;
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

    pub fn compare_evaluations(&self, ids: &[Uuid]) -> Result<Value> {
        if ids.is_empty() || ids.len() > 50 {
            return Err(Error::new(
                "INVALID_INPUT",
                "请提供 1 至 50 个同层级研究对象",
            ));
        }
        self.read(|db, _| {
            let mut seen = HashSet::new();
            let mut role = String::new();
            let mut template_type: Option<Value> = None;
            let mut comparable = true;
            let mut results = Vec::new();
            for &id in ids {
                if !seen.insert(id) {
                    continue;
                }
                let owner = require_record(db, id)?;
                ensure_active(&owner)?;
                if !matches!(owner.role(), "direction" | "topic")
                    || (!role.is_empty() && owner.role() != role)
                {
                    return Err(Error::new("INVALID_EVALUATION", "方向和具体选题应分别比较"));
                }
                if role.is_empty() {
                    role = owner.role().into();
                }
                let evaluation = current_evaluation(db, &owner)?;
                let score = if let Some(item) = &evaluation {
                    let key = comparison_template(item)?;
                    if let Some(existing) = &template_type {
                        comparable &= existing == &key;
                    } else {
                        template_type = Some(key);
                    }
                    Some(evaluation_summary(&item.fields)?)
                } else {
                    None
                };
                let mut references = HashMap::new();
                if let Some(item) = &evaluation {
                    for id in score_evidence_references(&item.fields)? {
                        if let std::collections::hash_map::Entry::Vacant(entry) =
                            references.entry(id)
                        {
                            if let Some(reference) = record_by_id(db, id)?.filter(|record| {
                                record.kind == Kind::Reference && record.deleted_at.is_none()
                            }) {
                                entry.insert(reference.title().to_owned());
                            }
                        }
                    }
                }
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
                    "evidence_references":references,"sections":sections}),
                );
            }
            Ok(json!({"role":role,"comparable":comparable,"items":results}))
        })
    }

    pub fn evaluation_overview(&self, role: &str) -> Result<Value> {
        let kind = match role {
            "direction" => Kind::Category,
            "topic" => Kind::Topic,
            _ => return Err(Error::new("INVALID_INPUT", "请选择方向或选题评分")),
        };
        self.read(|db, _| {
            let mut cursor = None;
            let mut current = Vec::new();
            loop {
                let page = crate::records::record_page(db, crate::RecordQuery {
                    kind: Some(kind), cursor, limit: Some(1000), include_archived: true, ..Default::default()
                })?;
                for owner in page.items.into_iter().filter(|owner| owner.role() == role) {
                    let Some(evaluation) = current_evaluation(db, &owner)? else { continue };
                    let template = &evaluation.fields["template_snapshot"];
                    let key = crate::journal::digest(&serde_json::to_vec(&comparison_template(&evaluation)?)?);
                    current.push(json!({"id": owner.id, "summary": evaluation_summary(&evaluation.fields)?,
                        "verification_status": evaluation.fields.get("verification_status").and_then(Value::as_str).unwrap_or("unverified"),
                        "template_key": key, "template_title": template.get("title"), "template_version": template.get("version")}));
                }
                cursor = page.next_cursor;
                if cursor.is_none() { break; }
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

use crate::journal::{FileChanges, digest};
use crate::records::{describe_markdown, persist_record, require_record};
use crate::workspace::write_new;
use crate::{Error, Fields, Kind, Record, Result, Workspace};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResearchConstraints {
    pub goal: String,
    pub background: String,
    pub equipment: String,
    pub compute: String,
    pub budget: String,
    pub time: String,
    pub interest: String,
    pub restrictions: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PromptRequest {
    pub id: Uuid,
    pub target_id: Option<Uuid>,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    #[serde(default)]
    pub include_constraints: bool,
}

const PROMPTS: &[(&str, &str, &[&str], &str, &str)] = &[
    (
        "科研领域细分",
        "领域",
        &["workspace", "branch"],
        "data_package",
        "按研究对象与方法划分该领域，解释分类边界、主要研究路线和有交集的分支。",
    ),
    (
        "科研方向探索",
        "领域",
        &["branch"],
        "data_package",
        "提出若干可容纳多项具体研究的方向，说明适合各方向的研究基础及方向边界。",
    ),
    (
        "完整方向调研",
        "方向",
        &["direction"],
        "data_package",
        "梳理方向的主要概念、技术路线、研究现状、前沿、已知缺口和所需条件。",
    ),
    (
        "方向前沿调研",
        "方向",
        &["direction", "section"],
        "update_package",
        "补充直接相关的近期研究，记录原始出处、时间和适用条件。",
    ),
    (
        "研究缺口挖掘",
        "方向",
        &["direction", "topic", "section"],
        "markdown",
        "对照相关工作，列出有证据的限制、仍待核验的判断和可检验的问题。",
    ),
    (
        "具体选题挖掘",
        "选题",
        &["direction"],
        "data_package",
        "整理候选具体选题，给出每个选题的研究问题、可验证假设和所需资源。",
    ),
    (
        "选题深度调研",
        "选题",
        &["topic"],
        "data_package",
        "说明研究问题、前沿成果、候选方法、可行性、验证路线与发表潜力。",
    ),
    (
        "研究方案与创新点分析",
        "选题",
        &["topic", "section"],
        "markdown",
        "对照相近论文，说明候选方法的差异、假设、验证指标和主要风险。",
    ),
    (
        "学习路线规划",
        "学习",
        &["direction", "topic"],
        "markdown",
        "列出前置知识、可验证的学习目标和按依赖顺序排列的资料。",
    ),
    (
        "研究条件及可行性分析",
        "选题",
        &["direction", "topic"],
        "markdown",
        "核对数据、工具、设备、算力、经费与可用时间，给出最低可行路线。",
    ),
    (
        "文献检索与补充",
        "文献",
        &["branch", "direction", "topic", "reference"],
        "data_package",
        "按相关性整理实际可查的来源、文献元数据、引用位置和各自支持的结论。",
    ),
    (
        "方向或选题综合评估",
        "评估",
        &["direction", "topic"],
        "data_package",
        "依据当前评分模板记录候选评分及证据，保留没有依据的维度为空。个人兴趣由用户填写。",
    ),
    (
        "多选题比较",
        "评估",
        &["comparison", "direction"],
        "markdown",
        "在同一维度下对比候选选题，标出资料缺失、证据强弱、风险和资源差异。",
    ),
    (
        "内容审查与增量更新",
        "更新",
        &["branch", "direction", "topic", "section"],
        "update_package",
        "找出错误、过时、存疑和遗漏之处，提出只涉及所选目标的更新。",
    ),
    (
        "完整方向包生成",
        "方向",
        &["direction"],
        "data_package",
        "按已选范围生成方向调研、候选选题、文献、资源和可选评估的数据包。",
    ),
];

pub(crate) fn insert_builtin_prompts(
    workspace: &Workspace,
    db: &Connection,
    created_at: &str,
) -> Result<()> {
    for (index, (title, group, applicable, mode, requirement)) in PROMPTS.iter().enumerate() {
        let id = Uuid::from_u128(0x33f7f292_fa0a_45cc_ad55_91f0806f1000 + (index as u128));
        let path = Kind::Prompt.body_path(id, None)?;
        let body = format!(
            "# {title}\n\n研究对象为「{{{{target_title}}}}」。{requirement}\n\n\
            研究目标 {{{{research_goal}}}}\n\
            调研截止日期 {{{{research_as_of}}}}\n\
            研究条件 {{{{constraints}}}}\n\n\
            引用真实原始来源并标明出处，区分已经核实的事实、分析和待验证推测。缺少依据时保留待核验项。\n"
        );
        write_new(&workspace.resolve(&path)?, body.as_bytes())?;
        let fields: Fields = serde_json::from_value(json!({
            "title":title,"group":group,"applicable_to":applicable,"output_mode":mode,
            "variables":[
                {"key":"target_title","label":"研究对象","required":true},
                {"key":"research_goal","label":"研究目标","required":false,"default":"按当前任务要求"},
                {"key":"research_as_of","label":"调研截止日期","required":false,"default":"由调研者标明"},
                {"key":"constraints","label":"研究条件","required":false,"default":"由用户补充"}
            ],
        }))?;
        let record = Record {
            id,
            kind: Kind::Prompt,
            scope_id: None,
            fields,
            body_hash: Some(digest(body.as_bytes())),
            body_path: Some(path),
            revision: 1,
            created_at: created_at.into(),
            updated_at: created_at.into(),
            archived_at: None,
            deleted_at: None,
            delete_batch_id: None,
            source: "builtin".into(),
        };
        persist_record(db, &record)?;
        crate::queries::index_record(db, workspace, &FileChanges::default(), &record, true)?;
    }
    Ok(())
}

impl Workspace {
    pub fn research_constraints(&self) -> Result<ResearchConstraints> {
        self.read(|db, _| constraints(db))
    }

    pub fn save_research_constraints(
        &self,
        operation: Uuid,
        settings: ResearchConstraints,
    ) -> Result<Value> {
        self.write_transaction(
            operation,
            &json!({"research_constraints":settings}),
            |db, _| {
                if constraints(db)? == settings {
                    return Ok((false, json!(settings)));
                }
                db.execute(
                    "INSERT INTO workspace_settings (key,value) VALUES ('research_constraints',?1)
                ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    [serde_json::to_string(&settings)?],
                )?;
                Ok((true, json!(settings)))
            },
        )
    }

    pub fn render_prompt(&self, request: PromptRequest) -> Result<Value> {
        self.read(|db,manifest|{
            let prompt=require_record(db,request.id)?;
            if prompt.kind!=Kind::Prompt || prompt.deleted_at.is_some() {
                return Err(Error::new("INVALID_PROMPT","请选择活动提示词模板"));
            }
            let mut values=request.values;
            if let Some(id)=request.target_id {
                let target=require_record(db,id)?;
                if target.deleted_at.is_some() {return Err(Error::new("RECORD_DELETED","所选调研对象已删除"));}
                let allowed=prompt.fields.get("applicable_to").and_then(Value::as_array);
                if !allowed.is_some_and(|items|items.iter().any(|value|value.as_str()==Some(target.role()))) {
                    return Err(Error::new("INVALID_TARGET","提示词模板不适用于所选对象"));
                }
                for (key,value) in [
                    ("target_title",target.title().to_owned()),("object_id",target.id.to_string()),
                    ("direction_title",target.title().to_owned()),("topic_title",target.title().to_owned()),
                    ("section_title",target.title().to_owned()),("workspace_name",manifest.name.clone()),
                ] { values.entry(key.to_owned()).or_insert(value); }
                if let Some(date)=target.fields.get("research_as_of").and_then(Value::as_str) {
                    values.entry("research_as_of".into()).or_insert(date.into());
                }
            }
            if request.include_constraints {
                let constraints=constraints(db)?;
                if !constraints.goal.trim().is_empty() {values.entry("research_goal".into()).or_insert(constraints.goal);}
                let parts=[
                    ("知识基础",constraints.background),("设备",constraints.equipment),("算力",constraints.compute),
                    ("经费",constraints.budget),("时间",constraints.time),("研究兴趣",constraints.interest),("实验约束",constraints.restrictions),
                ].into_iter().filter(|(_,value)|!value.trim().is_empty()).map(|(key,value)|format!("{key} {value}")).collect::<Vec<_>>();
                if !parts.is_empty() {values.entry("constraints".into()).or_insert(parts.join("。"));}
            }
            let markdown=describe_markdown(self,prompt)?;
            let body=markdown.body.as_deref().ok_or_else(||Error::new("INVALID_PROMPT","提示词正文不可读取"))?;
            let (text,used)=interpolate(body,&markdown.record.fields,&values)?;
            Ok(json!({"text":text,"variables":used,"template_id":request.id,"revision":markdown.record.revision}))
        })
    }
}

fn constraints(db: &Connection) -> Result<ResearchConstraints> {
    let stored: Option<String> = db
        .query_row(
            "SELECT value FROM workspace_settings WHERE key='research_constraints'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    stored
        .as_ref()
        .map(|value| serde_json::from_str(value).map_err(Into::into))
        .transpose()
        .map(|value| value.unwrap_or_default())
}

fn interpolate(
    body: &str,
    fields: &Fields,
    values: &BTreeMap<String, String>,
) -> Result<(String, BTreeSet<String>)> {
    let definitions = fields
        .get("variables")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::new("INVALID_PROMPT", "提示词变量定义缺失"))?;
    let mut declarations = BTreeMap::new();
    for variable in definitions {
        let key = variable
            .get("key")
            .or_else(|| variable.get("name"))
            .and_then(Value::as_str)
            .filter(|key| valid_key(key))
            .ok_or_else(|| Error::new("INVALID_PROMPT", "变量名称无效"))?;
        if declarations.insert(key, variable).is_some() {
            return Err(Error::new("INVALID_PROMPT", "变量名称重复"));
        }
    }
    let mut remainder = body;
    let mut rendered = String::with_capacity(body.len());
    let mut used = BTreeSet::new();
    let mut missing = BTreeSet::new();
    while let Some((prefix, after)) = remainder.split_once("{{") {
        rendered.push_str(prefix);
        let Some((key, rest)) = after.split_once("}}") else {
            return Err(Error::new("INVALID_PROMPT", "存在没有闭合的占位符"));
        };
        let key = key.trim();
        let info = declarations.get(key).ok_or_else(|| {
            Error::new("UNKNOWN_PROMPT_VARIABLE", format!("未声明提示词变量 {key}"))
        })?;
        let replacement = values
            .get(key)
            .map(String::as_str)
            .or_else(|| info.get("default").and_then(Value::as_str))
            .unwrap_or_default();
        if replacement.trim().is_empty() && info.get("required") == Some(&Value::Bool(true)) {
            missing.insert(key.to_owned());
        }
        rendered.push_str(replacement);
        used.insert(key.to_owned());
        remainder = rest;
    }
    if !missing.is_empty() {
        return Err(
            Error::new("PROMPT_VARIABLE_REQUIRED", "预览前需要填写必填变量")
                .with_details(json!({"variables":missing})),
        );
    }
    rendered.push_str(remainder);
    Ok((rendered, used))
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

use crate::{Error, Result};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Template {
    pub id: Uuid,
    pub version: u32,
    pub kind: String,
    pub title: String,
    pub applicable_to: Vec<String>,
    pub definition: Value,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub builtin: bool,
}

pub(crate) const DIRECTORY_TEMPLATE_ID: Uuid =
    Uuid::from_u128(0xc749cc33_64c3_4427_9587_0fe32e321007);

const BRANCH_SECTIONS: &[(&str, &str)] = &[
    ("overview", "分类概述"),
    ("foundations", "领域边界与关键概念"),
    ("branches", "主要研究分支"),
    ("state_of_art", "研究现状与前沿"),
    ("learning_resources", "参考学习资料"),
    ("personal_notes", "个人笔记"),
];

const DIRECTION_SECTIONS: &[(&str, &str)] = &[
    ("overview", "方向概述"),
    ("significance", "研究意义"),
    ("foundations", "基础知识"),
    ("history", "发展历程"),
    ("state_of_art", "研究现状"),
    ("frontier", "前沿进展"),
    ("approaches", "主流技术路线"),
    ("questions", "核心研究问题"),
    ("gaps", "现有研究缺口"),
    ("opportunities", "潜在突破口"),
    ("applications", "应用场景"),
    ("requirements", "研究条件"),
    ("learning_path", "学习路线"),
    ("publication_landscape", "发表情况"),
    ("outlook", "发展前景"),
    ("synthesis", "综合分析"),
    ("personal_notes", "个人笔记"),
];

const TOPIC_SECTIONS: &[(&str, &str)] = &[
    ("overview", "选题介绍"),
    ("foundations", "相关基础知识"),
    ("state_of_art", "相关研究现状"),
    ("frontier", "前沿进展"),
    ("gaps", "研究缺口与证据"),
    ("hypotheses", "科学问题与假设"),
    ("approach", "潜在研究方案"),
    ("novelty", "创新点与相关工作对比"),
    ("feasibility", "可行性分析"),
    ("validation", "验证与评价设想"),
    ("publication", "发表潜力"),
    ("risks", "风险与待解决问题"),
    ("next_steps", "下一步调研"),
    ("synthesis", "综合分析"),
    ("personal_notes", "个人笔记"),
];

const REFERENCE_SECTIONS: &[(&str, &str)] = &[
    ("contribution", "核心贡献"),
    ("method", "方法与假设"),
    ("validation", "实验或证明"),
    ("limitations", "局限"),
    ("insight", "对当前研究的启发"),
    ("personal_notes", "个人笔记"),
];

struct Dimension {
    key: &'static str,
    title: &'static str,
    lower_better: bool,
    anchors: [&'static str; 3],
}

const DIRECTION_SCORES: &[Dimension] = &[
    Dimension {
        key: "academic_value",
        title: "学术价值",
        lower_better: false,
        anchors: ["价值不明", "有明确研究价值", "涉及重要基础或实际问题"],
    },
    Dimension {
        key: "growth",
        title: "发展潜力",
        lower_better: false,
        anchors: ["趋于收缩", "发展稳定", "存在显著发展空间"],
    },
    Dimension {
        key: "innovation",
        title: "创新空间",
        lower_better: false,
        anchors: ["可研究空间狭窄", "有若干开放问题", "多个重要待解问题"],
    },
    Dimension {
        key: "activity",
        title: "研究活跃度",
        lower_better: false,
        anchors: ["很少有效研究", "持续研究", "高度活跃且有高质量成果"],
    },
    Dimension {
        key: "entry_barrier",
        title: "研究门槛",
        lower_better: true,
        anchors: ["可快速入门", "需系统学习", "长期高门槛或特殊条件"],
    },
    Dimension {
        key: "resource_fit",
        title: "资源匹配度",
        lower_better: false,
        anchors: ["超出现有条件", "部分匹配", "现有条件基本足够"],
    },
    Dimension {
        key: "independent",
        title: "独立研究可行性",
        lower_better: false,
        anchors: ["依赖大型团队", "小团队可尝试", "个人可开展"],
    },
    Dimension {
        key: "publication",
        title: "高水平论文潜力",
        lower_better: false,
        anchors: ["缺乏清晰机会", "有待验证机会", "有明确且值得验证的贡献空间"],
    },
    Dimension {
        key: "accumulation",
        title: "长期积累价值",
        lower_better: false,
        anchors: ["可迁移价值有限", "有一定积累", "可长期积累与延展"],
    },
    Dimension {
        key: "interest",
        title: "个人兴趣",
        lower_better: false,
        anchors: ["无兴趣", "一般", "强烈且持续兴趣"],
    },
];

const TOPIC_SCORES: &[Dimension] = &[
    Dimension {
        key: "research_value",
        title: "研究价值",
        lower_better: false,
        anchors: ["问题价值不明", "有明确价值", "解决重要研究问题"],
    },
    Dimension {
        key: "novelty",
        title: "创新空间",
        lower_better: false,
        anchors: ["高度重复", "有可检验改进", "有清晰且重要的潜在原创贡献"],
    },
    Dimension {
        key: "feasibility",
        title: "可行性",
        lower_better: false,
        anchors: ["缺乏可实施路径", "有待验证路径", "具有可执行的低风险路径"],
    },
    Dimension {
        key: "resource_fit",
        title: "资源匹配度",
        lower_better: false,
        anchors: ["条件不足", "需部分补充", "现有条件足够"],
    },
    Dimension {
        key: "difficulty",
        title: "研究难度",
        lower_better: true,
        anchors: ["较易", "中等", "极高或存在重大技术壁垒"],
    },
    Dimension {
        key: "publication",
        title: "发表潜力",
        lower_better: false,
        anchors: ["贡献不足", "有待验证", "有潜在高水平贡献且有相关证据"],
    },
    Dimension {
        key: "validation",
        title: "验证可行性",
        lower_better: false,
        anchors: ["难以验证", "有待验证方法", "可明确证明或复现实验"],
    },
    Dimension {
        key: "interest",
        title: "个人兴趣",
        lower_better: false,
        anchors: ["无兴趣", "一般", "强烈兴趣"],
    },
];

pub(crate) fn insert_builtin_templates(connection: &Connection) -> Result<()> {
    for (ordinal, role, title, sections) in [
        (1, "branch", "普通分类调研", BRANCH_SECTIONS),
        (2, "direction", "方向调研", DIRECTION_SECTIONS),
        (3, "topic", "选题调研", TOPIC_SECTIONS),
        (4, "reference", "文献阅读笔记", REFERENCE_SECTIONS),
    ] {
        let sections: Vec<Value> = sections
            .iter()
            .map(|(key, title)| {
                let personal = *key == "personal_notes";
                json!({"key": key, "title": title, "tracked": !personal, "personal": personal})
            })
            .collect();
        insert_builtin(
            connection,
            ordinal,
            role,
            "content",
            title,
            json!({"sections": sections}),
        )?;
    }
    for (ordinal, role, title, scores) in [
        (5, "direction", "方向评估", DIRECTION_SCORES),
        (6, "topic", "选题评估", TOPIC_SCORES),
    ] {
        let dimensions: Vec<Value> = scores
            .iter()
            .map(|dimension| {
                json!({
                    "key": dimension.key,
                    "title": dimension.title,
                    "min": 0,
                    "max": 10,
                    "direction": if dimension.lower_better { "lower_better" } else { "higher_better" },
                    "weight": 1,
                    "anchors": {
                        "0": dimension.anchors[0],
                        "5": dimension.anchors[1],
                        "10": dimension.anchors[2],
                    }
                })
            })
            .collect();
        insert_builtin(
            connection,
            ordinal,
            role,
            "score",
            title,
            json!({"dimensions": dimensions}),
        )?;
    }
    directory_template(connection)?;
    Ok(())
}

pub(crate) fn directory_definition() -> Template {
    Template {
        id: DIRECTORY_TEMPLATE_ID,
        version: 1,
        kind: "content".into(),
        title: "目录结构".into(),
        applicable_to: vec!["branch".into(), "direction".into()],
        definition: json!({"sections":[]}),
        description: None,
        builtin: true,
    }
}

pub(crate) fn directory_template(connection: &Connection) -> Result<Template> {
    let template = directory_definition();
    if let Some(stored) = template_by_version(connection, template.id, template.version)? {
        if !equivalent_template(&stored, &template) {
            return Err(Error::new(
                "TEMPLATE_CONFLICT",
                "目录结构模板的保留版本与内置定义不一致",
            ));
        }
        return Ok(stored);
    }
    persist_template(connection, &template)?;
    Ok(template)
}

fn insert_builtin(
    connection: &Connection,
    ordinal: u128,
    role: &str,
    kind: &str,
    title: &str,
    definition: Value,
) -> Result<()> {
    let id = Uuid::from_u128(0xc749cc33_64c3_4427_9587_0fe32e321000 + ordinal);
    connection.execute(
        "INSERT INTO template_versions (id, version, kind, title, applicable_to, definition, builtin)
         VALUES (?1, 1, ?2, ?3, ?4, ?5, 1)",
        params![id.to_string(), kind, title, json!([role]).to_string(), definition.to_string()],
    )?;
    Ok(())
}

pub(crate) fn list_templates(connection: &Connection) -> Result<Vec<Template>> {
    let mut statement = connection.prepare(
        "SELECT id, version, kind, title, applicable_to, definition, description, builtin
         FROM template_versions ORDER BY builtin DESC, title, version",
    )?;
    let mut rows = statement.query([])?;
    let mut templates = Vec::new();
    while let Some(row) = rows.next()? {
        templates.push(read_template(row)?);
    }
    Ok(templates)
}

fn read_template(row: &rusqlite::Row<'_>) -> Result<Template> {
    let id: String = row.get(0)?;
    Ok(Template {
        id: Uuid::parse_str(&id)
            .map_err(|_| Error::new("WORKSPACE_CORRUPT", "模板 ID 无法解析"))?,
        version: row.get(1)?,
        kind: row.get(2)?,
        title: row.get(3)?,
        applicable_to: serde_json::from_str(&row.get::<_, String>(4)?)?,
        definition: serde_json::from_str(&row.get::<_, String>(5)?)?,
        description: row.get(6)?,
        builtin: row.get(7)?,
    })
}

pub(crate) fn template_by_version(
    connection: &Connection,
    id: Uuid,
    version: u32,
) -> Result<Option<Template>> {
    let mut statement = connection.prepare_cached(
        "SELECT id, version, kind, title, applicable_to, definition, description, builtin
         FROM template_versions WHERE id = ?1 AND version = ?2",
    )?;
    let mut rows = statement.query(params![id.to_string(), version])?;
    rows.next()?.map(read_template).transpose()
}

pub(crate) fn default_template(
    connection: &Connection,
    role: &str,
    kind: &str,
) -> Result<Template> {
    let mut statement = connection.prepare_cached(
        "SELECT id, version, kind, title, applicable_to, definition, description, builtin
         FROM template_versions
         WHERE kind = ?1 AND builtin = 1
             AND id <> ?3
             AND EXISTS (SELECT 1 FROM json_each(applicable_to) WHERE value = ?2)
         ORDER BY version DESC LIMIT 1",
    )?;
    let mut rows = statement.query(params![kind, role, DIRECTORY_TEMPLATE_ID.to_string()])?;
    rows.next()?
        .map(read_template)
        .transpose()?
        .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "没有适用的内置模板"))
}

pub(crate) fn persist_template(connection: &Connection, template: &Template) -> Result<()> {
    validate_template(template)?;
    let collides: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM records WHERE id = ?1)",
        [template.id.to_string()],
        |row| row.get(0),
    )?;
    if collides {
        return Err(Error::new("DUPLICATE_ID", "模板 ID 与科研对象冲突"));
    }
    connection.execute(
        "INSERT INTO template_versions (id, version, kind, title, applicable_to, definition, description)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            template.id.to_string(), template.version, template.kind, template.title,
            serde_json::to_string(&template.applicable_to)?,
            serde_json::to_string(&template.definition)?,
            template.description,
        ],
    )?;
    Ok(())
}

pub(crate) fn equivalent_template(left: &Template, right: &Template) -> bool {
    left.kind == right.kind
        && left.applicable_to.len() == right.applicable_to.len()
        && left
            .applicable_to
            .iter()
            .all(|role| right.applicable_to.contains(role))
        && left.definition == right.definition
}

pub(crate) fn validate_template(template: &Template) -> Result<()> {
    if template.version == 0
        || template.title.trim().is_empty()
        || template.applicable_to.is_empty()
    {
        return Err(Error::new(
            "INVALID_TEMPLATE",
            "模板名称、版本或适用类型无效",
        ));
    }
    let (types, sections) = match template.kind.as_str() {
        "content" => (&["branch", "direction", "topic", "reference"][..], true),
        "score" => (&["direction", "topic"][..], false),
        _ => return Err(Error::new("INVALID_TEMPLATE", "模板类型无效")),
    };
    if !template
        .applicable_to
        .iter()
        .all(|role| types.contains(&role.as_str()))
    {
        return Err(Error::new("INVALID_TEMPLATE", "模板适用类型无效"));
    }
    if sections {
        let entries = template
            .definition
            .get("sections")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::new("INVALID_TEMPLATE", "内容模板需要板块数组"))?;
        let mut seen = std::collections::HashSet::new();
        for entry in entries {
            let fields = entry
                .as_object()
                .ok_or_else(|| Error::new("INVALID_TEMPLATE", "板块项须为对象"))?;
            let key = crate::records::required_string(fields, "key")?;
            crate::records::required_string(fields, "title")?;
            if !seen.insert(key)
                || key.len() > 100
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                || !["tracked", "personal"]
                    .iter()
                    .all(|field| fields.get(*field).is_some_and(Value::is_boolean))
            {
                return Err(Error::new("INVALID_TEMPLATE", "板块键或跟踪设置无效"));
            }
        }
    } else {
        crate::evaluation::dimension_values(&template.definition["dimensions"])?;
    }
    Ok(())
}

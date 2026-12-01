# 发给 AI 的 ResearchAtlas 方向调研 JSON 模板

把这份文件发给 AI，并另说一句「请按本文件调研 **方向名称**，返回 `方向调研结果.json`」。AI 可以在另一台电脑上完成调研。若你有要求，可在同一句话中补充范围、检索截止日期或重点问题。

**AI 交付一个可直接导入的 JSON。** 这份说明用于新建一个选题方向，并填写方向层面的调研正文。要在已有方向下新增具体选题，请使用 [具体选题调研模板](AI具体选题调研导入模板.md)。

## 给 AI 的任务说明

1. 调研用户指定的方向。按示例中的 16 个普通板块组织资料，每板块写一篇可单独阅读的 Markdown。将示意内容换成实际调研文本。对材料不足的板块写明待核验问题和下一步检索计划。
2. 将结论、证据和推测分别表述。对正文实际引用且信息可核实的每篇文献，在 `records` 中建立一条 `reference`，并用 `reference_link` 关联到方向或引用它的板块；同一篇文献在本包内只建一条书目，可由多个关联共用。填写核实过的题名、作者、年份、DOI 或来源网址，并说明它支持哪项判断。DOI 不是必填；文献页码、章节、检索截止日期等按实际情况填写，未知信息不要猜测。无法核实具体文献时，标明待检索，不生成虚构书目。
3. 返回**一个 UTF-8 JSON 文件** `方向调研结果.json`，顶层只包含 `manifest` 和 `records`。每份 Markdown 正文写在对应板块记录的 `body` 字符串，和 `fields` 同级。只有文本输出能力时，返回一个完整的 JSON 代码块。JSON 字符串中的换行写成 `\n`，引号写成 `\"`。
4. 每次生成新 UUID 作为 `manifest.package_id`，填实际打包时间 ISO 8601。保留示例的 `format`、`schema_version`、`package_type` 和 `records_file`。此任务生成独立方向包。使用包内 `{"local":"record_key"}` 建立引用，由用户在导入时决定目录归属。省略本地 ID、任务 ID、工作区 ID、文件清单、现有对象基线和当前评分指针。
5. 在 `records` 中保留一个 `kind: "category"`、`fields.role: "direction"` 的根对象。给每个非个人板块写一条 `kind: "section"`，以 `fields.owner: {"local":"direction"}` 指向根。所有记录用 `op: "create"`。保留示例的板块 `key`，每条记录使用唯一的 `record_key`。
6. 方向属性的填写规则见下表。调研正文设为草稿，个人笔记、关注度、核验状态和当前评分留给用户处理。

## 方向属性字段

字段写入根记录的 `fields`，表中的命名与 JSON 示例一致。板块状态与方向整体调研状态分别记录。

| JSON 字段 | 值与填写要求 |
| --- | --- |
| `title`、`role` | 必填。名称用用户给定的方向名称，角色固定为 `direction` |
| `title_en` | 可选英文名称，字符串 |
| `aliases`、`keywords`、`search_terms`、`tags` | 可选字符串数组。分别记录别名与缩写、研究关键词、检索词或检索式、自定义标签 |
| `summary` | 可选简明摘要，字符串。长正文放到相应板块 |
| `research_status` | 可选，`unresearched` 未调研、`researching` 调研中、`researched` 已整理、`needs_update` 待更新。AI 草稿用 `researching` |
| `attention` | 可选，`low`、`normal`、`high` 对应低、普通、高。AI 可省略或留 `null` |
| `research_as_of` | 可选，实际资料覆盖截止日期，`YYYY-MM-DD` 或 `null` |
| `sort_order` | 可选整数，默认可填 `0`。板块内可按顺序填整数 |
| `source_note` | 可选字符串，可简述资料范围及需要人工核验的事项 |

板块记录的 `fields` 使用 `owner`、`owner_type`、`key`、`title` 定位板块。可选字段包括 `sort_order`、`content_status`、`research_as_of` 和 `source_note`。独立新增方向默认使用「目录结构」模板，包内提供的板块会按记录导入。需要个人笔记或跟踪调研完整度时，可在方向页通过「应用内容模板」选择「方向调研」。

## 完整单文件 JSON 示例

下例包含一条方向记录、全部 16 个普通板块及一条合成文献和关联。交付时改掉示例方向、UUID 和时间，逐项换掉方括号中的写作说明，并将示例书目及证据替换为实际核实的资料；没有可核实文献时，删除示例文献、关联和证据记录。

```json
{
  "manifest": {
    "format": "research-topic-package",
    "schema_version": "1.0",
    "package_id": "c2aafcb7-54de-4bca-9589-0a17aa6435ef",
    "package_type": "direction",
    "title": "低时延多链路调度 · 方向调研",
    "created_at": "2026-11-27T00:00:00Z",
    "source": {
      "kind": "ai"
    },
    "roots": [
      {
        "local": "direction"
      }
    ],
    "records_file": "records.json"
  },
  "records": [
    {
      "record_key": "direction",
      "kind": "category",
      "op": "create",
      "fields": {
        "title": "低时延多链路调度",
        "role": "direction",
        "title_en": "Low-Latency Multi-Link Scheduling",
        "aliases": [],
        "summary": "研究多链路调度降低尾时延的条件与方法。",
        "keywords": [
          "多链路",
          "尾时延"
        ],
        "search_terms": [
          "multi-link scheduling tail latency"
        ],
        "tags": [
          "无线网络"
        ],
        "research_status": "researching",
        "attention": null,
        "research_as_of": null,
        "sort_order": 0,
        "source_note": "AI 调研草稿，来源待人工核验。"
      }
    },
    {"record_key":"section_overview","kind":"section","op":"create","body":"## 方向概述\n\n[界定研究对象、背景、范围与边界。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"overview","title":"方向概述","sort_order":0,"content_status":"draft"}},
    {"record_key":"section_significance","kind":"section","op":"create","body":"## 研究意义\n\n[分别说明学术价值与实际价值。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"significance","title":"研究意义","sort_order":1,"content_status":"draft"}},
    {"record_key":"section_foundations","kind":"section","op":"create","body":"## 基础知识\n\n[整理必需的协议、理论、算法和术语。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"foundations","title":"基础知识","sort_order":2,"content_status":"draft"}},
    {"record_key":"section_history","kind":"section","op":"create","body":"## 发展历程\n\n[按时间列代表工作与路线变化。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"history","title":"发展历程","sort_order":3,"content_status":"draft"}},
    {"record_key":"section_state_of_art","kind":"section","op":"create","body":"## 研究现状\n\n[总结常用方法、成熟程度及已解决的问题。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"state_of_art","title":"研究现状","sort_order":4,"content_status":"draft"}},
    {"record_key":"section_frontier","kind":"section","op":"create","body":"## 前沿进展\n\n结合[代表性成果](ref:local/paper_example)，说明方法的时间、适用范围及影响。\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"frontier","title":"前沿进展","sort_order":5,"content_status":"draft"}},
    {"record_key":"section_approaches","kind":"section","op":"create","body":"## 主流技术路线\n\n[比较各路线的原理、前提、适用场景和代价。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"approaches","title":"主流技术路线","sort_order":6,"content_status":"draft"}},
    {"record_key":"section_questions","kind":"section","op":"create","body":"## 核心研究问题\n\n[列出主要研究问题与关键挑战。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"questions","title":"核心研究问题","sort_order":7,"content_status":"draft"}},
    {"record_key":"section_gaps","kind":"section","op":"create","body":"## 现有研究缺口\n\n[逐条写缺口、依据和待核验事项。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"gaps","title":"现有研究缺口","sort_order":8,"content_status":"draft"}},
    {"record_key":"section_opportunities","kind":"section","op":"create","body":"## 潜在突破口\n\n[写可测试的想法与成立条件。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"opportunities","title":"潜在突破口","sort_order":9,"content_status":"draft"}},
    {"record_key":"section_applications","kind":"section","op":"create","body":"## 应用场景\n\n[说明业务需求、场景、指标与约束。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"applications","title":"应用场景","sort_order":10,"content_status":"draft"}},
    {"record_key":"section_requirements","kind":"section","op":"create","body":"## 研究条件\n\n[列知识、数据、设备、工具与算力条件。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"requirements","title":"研究条件","sort_order":11,"content_status":"draft"}},
    {"record_key":"section_learning_path","kind":"section","op":"create","body":"## 学习路线\n\n[列前置知识、教材、标准、论文和实践的先后。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"learning_path","title":"学习路线","sort_order":12,"content_status":"draft"}},
    {"record_key":"section_publication_landscape","kind":"section","op":"create","body":"## 发表情况\n\n[列有来源的会议、期刊和常见贡献类型。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"publication_landscape","title":"发表情况","sort_order":13,"content_status":"draft"}},
    {"record_key":"section_outlook","kind":"section","op":"create","body":"## 发展前景\n\n[判断趋势、可能的延展方向和主要风险。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"outlook","title":"发展前景","sort_order":14,"content_status":"draft"}},
    {"record_key":"section_synthesis","kind":"section","op":"create","body":"## 综合分析\n\n[总结优先研究的问题、理由与下一步。]\n","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"synthesis","title":"综合分析","sort_order":15,"content_status":"draft"}},
    {
      "record_key": "paper_example",
      "kind": "reference",
      "op": "create",
      "fields": { "title": "多链路调度研究（合成示例）", "type": "article", "authors": ["示例作者"], "year": 2024 }
    },
    {
      "record_key": "direction_paper_example",
      "kind": "relation",
      "op": "create",
      "fields": { "relation_type": "reference_link", "from": {"local":"direction"}, "from_type": "category", "to": {"local":"paper_example"}, "to_type": "reference" }
    },
    {
      "record_key": "frontier_paper_example",
      "kind": "relation",
      "op": "create",
      "fields": { "relation_type": "reference_link", "from": {"local":"section_frontier"}, "from_type": "section", "to": {"local":"paper_example"}, "to_type": "reference" }
    },
    {
      "record_key": "frontier_evidence_example",
      "kind": "reference_evidence",
      "op": "create",
      "fields": { "relation": {"local":"frontier_paper_example"}, "purpose": "前沿背景", "note": "合成示例；请替换为真实文献支持的内容。" }
    }
  ]
}
```

## 文献与其他结构化材料

实际引用的文献及其关联应按上面的方式写入同一个 `records` 数组。如果用户还要求一并导入选题或其他材料，也将它们作为独立记录加入。同一来源由多条关联共用一条文献记录，根对象仍然只有方向。

| 内容 | 记录格式与连接方式 |
| --- | --- |
| 候选选题 | `kind: "topic"`，`fields` 至少含 `title` 和 `direction: {"local":"direction"}`。可加 `summary`、`keywords`、`decision_status: "candidate"` |
| 文献 | `kind: "reference"`，`fields` 至少含 `title` 和 `type`，类型用 `article`、`conference`、`preprint`、`book`、`standard`、`thesis`、`report` 或 `other`。可补 `authors` 字符串数组、`year` 整数、`venue`、`publisher`、`doi`、`identifiers`、`url`、`abstract`；`identifiers` 可用 `{"arxiv":"实际编号"}` 这样的对象，DOI 选填 |
| 科研资源 | `kind: "resource"`，`fields` 至少含 `title` 和 `type`，类型用 `dataset`、`software`、`repository`、`course`、`website`、`benchmark`、`lab` 或 `other`。可补 `url`、`version`、`organization`、`license`、`summary` |
| 把材料挂到方向 | `kind: "relation"`，`fields` 含 `relation_type: "reference_link"` 或 `"resource_link"`、`from: {"local":"direction"}`、`from_type: "category"`、`to: {"local":"材料的 record_key"}`、`to_type: "reference"` 或 `"resource"`。要关联到具体板块时，`from` 指向该板块记录，`from_type` 用 `section` |
| 文献证据 | `kind: "reference_evidence"`，`fields` 含 `relation: {"local":"文献关联记录的 record_key"}` 和 `purpose`。可加 `locator: {"page":"3","section":"方法"}` 和 `note`。只填写实际核验过的位置 |

每条记录都须给出唯一的 `record_key` 和 `op: "create"`。文献及材料必须能从方向、选题或板块通过包内关系找到。要从板块正文打开引用，使用 `[引用文字](ref:local/paper_example)`，并让该文献关联指向引用它的板块。普通 Markdown 引文随正文保存。结构化文献进入工作区文献库。方向文献可在 **科研资源 → 直接关联** 查看，板块文献可在板块材料及方向的汇总视图查看。

## 用户怎样手动导入

1. 保存 AI 返回的 `方向调研结果.json`。如果 AI 回复的是代码块，只保存 JSON 本体。
2. 在 ResearchAtlas 顶部选 **导入 → 选择 JSON 或 ZIP**，打开 JSON。选择上级普通分类或工作区根目录后点 **导入**，再到方向的 **调研** 页查看正文。
   如果匹配的文献或相同附件已归档，界面会提示取消归档、另建或跳过；取消归档是独立操作，不会因取消后续导入而撤销。
3. 如果要更新已有方向，在该方向登记调研任务并授权板块，再从原任务回写。更新需要原工作区、任务、板块 UUID、修订号和正文基线。 [方向任务回写步骤](科研内容填写指南.md#7-让-ai-返回可导入的调研结果)

旧版结果如果已保存为含 `manifest`、`records`、`markdown` 的 JSON，可用 [旧版转换脚本](../scripts/convert-direction-research-json.ps1) 生成目录包，然后从顶部 **导入 → 选择包文件夹** 打开。

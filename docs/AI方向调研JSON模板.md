# 发给 AI 的 ResearchAtlas 方向调研 JSON 模板

把这份文件发给 AI，并另说一句「请按本文件调研 **方向名称**，返回 `方向调研结果.json`」。AI 可以在另一台电脑上完成调研。若你有要求，可在同一句话中补充范围、检索截止日期或重点问题。

**AI 的交付物只有一个 JSON。** 示例里的 `content/history.md` 对应「发展历程」，`content/approaches.md` 对应「主流技术路线」。这些路径在 JSON 中用来配对板块和正文。AI 把全文写在顶层 `markdown` 的同名键下。

## 给 AI 的任务说明

1. 调研用户指定的方向。按示例中的 16 个普通板块组织资料，每板块写一篇可单独阅读的 Markdown。将示意内容换成实际调研文本。对材料不足的板块写明待核验问题和下一步检索计划。
2. 将结论、证据和推测分别表述。引用文献时给出核实过的题名、作者、年份、DOI 或来源网址，并说明它支持哪项判断。文献页码、章节、检索截止日期等信息按实际情况填写。未知的可选资料可省略。
3. 返回**一个 UTF-8 JSON 文件** `方向调研结果.json`，顶层包含 `manifest`、`records`、`markdown`。如果只能输出文本，请给出完整的单个 JSON 代码块，方便用户保存。JSON 使用双引号，Markdown 的换行在字符串内写成 `\n`，引号写成 `\"`。
4. 每次生成新 UUID 作为 `manifest.package_id`，填实际打包时间 ISO 8601。保留示例的 `format`、`schema_version`、`package_type` 和 `records_file`。此任务生成独立方向包。使用包内 `{"local":"record_key"}` 建立引用，由用户在导入时决定目录归属。省略本地 ID、任务 ID、工作区 ID、文件清单、现有对象基线和当前评分指针。
5. 在 `records` 中保留一个 `kind: "category"`、`fields.role: "direction"` 的根对象。给每个非个人板块写一条 `kind: "section"`，以 `owner: {"local":"direction"}` 指向根。所有记录用 `op: "create"`。保留示例的板块 `key`，`record_key` 则是包内唯一的引用名。每个 `body_file` 对应 `markdown` 中的同名键。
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

板块记录的 `fields` 使用 `owner`、`owner_type`、`key`、`title` 定位板块。正文路径统一用 `content/英文板块键.md`。可选字段包括 `sort_order`、`content_status`、`research_as_of` 和 `source_note`。工作区会按其内容模板生成个人笔记板块，供用户自行填写。

## 完整单文件 JSON 示例

下例包含一条方向记录和全部 16 个普通板块。交付时改掉示例方向、UUID 和时间，逐项换掉方括号中的写作说明。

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
    {"record_key":"section_overview","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"overview","title":"方向概述","body_file":"content/overview.md","sort_order":0,"content_status":"draft"}},
    {"record_key":"section_significance","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"significance","title":"研究意义","body_file":"content/significance.md","sort_order":1,"content_status":"draft"}},
    {"record_key":"section_foundations","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"foundations","title":"基础知识","body_file":"content/foundations.md","sort_order":2,"content_status":"draft"}},
    {"record_key":"section_history","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"history","title":"发展历程","body_file":"content/history.md","sort_order":3,"content_status":"draft"}},
    {"record_key":"section_state_of_art","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"state_of_art","title":"研究现状","body_file":"content/state_of_art.md","sort_order":4,"content_status":"draft"}},
    {"record_key":"section_frontier","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"frontier","title":"前沿进展","body_file":"content/frontier.md","sort_order":5,"content_status":"draft"}},
    {"record_key":"section_approaches","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"approaches","title":"主流技术路线","body_file":"content/approaches.md","sort_order":6,"content_status":"draft"}},
    {"record_key":"section_questions","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"questions","title":"核心研究问题","body_file":"content/questions.md","sort_order":7,"content_status":"draft"}},
    {"record_key":"section_gaps","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"gaps","title":"现有研究缺口","body_file":"content/gaps.md","sort_order":8,"content_status":"draft"}},
    {"record_key":"section_opportunities","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"opportunities","title":"潜在突破口","body_file":"content/opportunities.md","sort_order":9,"content_status":"draft"}},
    {"record_key":"section_applications","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"applications","title":"应用场景","body_file":"content/applications.md","sort_order":10,"content_status":"draft"}},
    {"record_key":"section_requirements","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"requirements","title":"研究条件","body_file":"content/requirements.md","sort_order":11,"content_status":"draft"}},
    {"record_key":"section_learning_path","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"learning_path","title":"学习路线","body_file":"content/learning_path.md","sort_order":12,"content_status":"draft"}},
    {"record_key":"section_publication_landscape","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"publication_landscape","title":"发表情况","body_file":"content/publication_landscape.md","sort_order":13,"content_status":"draft"}},
    {"record_key":"section_outlook","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"outlook","title":"发展前景","body_file":"content/outlook.md","sort_order":14,"content_status":"draft"}},
    {"record_key":"section_synthesis","kind":"section","op":"create","fields":{"owner":{"local":"direction"},"owner_type":"category","key":"synthesis","title":"综合分析","body_file":"content/synthesis.md","sort_order":15,"content_status":"draft"}}
  ],
  "markdown": {
    "content/overview.md": "## 方向概述\n\n[界定研究对象、背景、范围与边界。]\n",
    "content/significance.md": "## 研究意义\n\n[分别说明学术价值与实际价值。]\n",
    "content/foundations.md": "## 基础知识\n\n[整理必需的协议、理论、算法和术语。]\n",
    "content/history.md": "## 发展历程\n\n[按时间列代表工作与路线变化。]\n",
    "content/state_of_art.md": "## 研究现状\n\n[总结常用方法、成熟程度及已解决的问题。]\n",
    "content/frontier.md": "## 前沿进展\n\n[写近年代表性成果、时间、原始出处与影响。]\n",
    "content/approaches.md": "## 主流技术路线\n\n[比较各路线的原理、前提、适用场景和代价。]\n",
    "content/questions.md": "## 核心研究问题\n\n[列出主要研究问题与关键挑战。]\n",
    "content/gaps.md": "## 现有研究缺口\n\n[逐条写缺口、依据和待核验事项。]\n",
    "content/opportunities.md": "## 潜在突破口\n\n[写可测试的想法与成立条件。]\n",
    "content/applications.md": "## 应用场景\n\n[说明业务需求、场景、指标与约束。]\n",
    "content/requirements.md": "## 研究条件\n\n[列知识、数据、设备、工具与算力条件。]\n",
    "content/learning_path.md": "## 学习路线\n\n[列前置知识、教材、标准、论文和实践的先后。]\n",
    "content/publication_landscape.md": "## 发表情况\n\n[列有来源的会议、期刊和常见贡献类型。]\n",
    "content/outlook.md": "## 发展前景\n\n[判断趋势、可能的延展方向和主要风险。]\n",
    "content/synthesis.md": "## 综合分析\n\n[总结优先研究的问题、理由与下一步。]\n"
  }
}
```

## 按需添加结构化材料

如果用户要求一并导入选题或材料，将新增对象作为独立记录放进同一个 `records` 数组。对同一来源可由多条关联共用一条引用。根对象仍然只有方向。

| 内容 | 记录格式与连接方式 |
| --- | --- |
| 候选选题 | `kind: "topic"`，`fields` 至少含 `title` 和 `direction: {"local":"direction"}`。可加 `summary`、`keywords`、`decision_status: "candidate"` |
| 文献 | `kind: "reference"`，`fields` 至少含 `title` 和 `type`，类型用 `article`、`conference`、`preprint`、`book`、`standard`、`thesis`、`report` 或 `other`。可补 `authors` 字符串数组、`year` 整数、`venue`、`doi`、`url`、`abstract` |
| 科研资源 | `kind: "resource"`，`fields` 至少含 `title` 和 `type`，类型用 `dataset`、`software`、`repository`、`course`、`website`、`benchmark`、`lab` 或 `other`。可补 `url`、`version`、`organization`、`license`、`summary` |
| 把材料挂到方向 | `kind: "relation"`，`fields` 含 `relation_type: "reference_link"` 或 `"resource_link"`、`from: {"local":"direction"}`、`from_type: "category"`、`to: {"local":"材料的 record_key"}`、`to_type: "reference"` 或 `"resource"`。要关联到具体板块时，`from` 指向该板块记录，`from_type` 用 `section` |
| 文献证据 | `kind: "reference_evidence"`，`fields` 含 `relation: {"local":"文献关联记录的 record_key"}` 和 `purpose`。可加 `locator: {"page":"3","section":"方法"}` 和 `note`。只填写实际核验过的位置 |

每条可选记录也须给出唯一的 `record_key` 和 `op: "create"`。这些材料必须能从方向或其板块通过包内关系找到。直接写进 Markdown 的文献描述会作为正文保存。要让文献出现在文献库和关联面板，请同时提供结构化文献与关联记录。

## 用户怎样手动导入

当前应用的交换包入口读取 ZIP 或目录包。你运行本机转换脚本时，脚本才会把 JSON 中的各段正文写成 `.md` 文件，并和清单一起放进一个导入目录。

1. 保存 AI 返回的 `方向调研结果.json`。若回复里有代码围栏，只保存 JSON 本体。
2. 从本项目根目录打开 **PowerShell 7**，把命令中的 JSON 路径改为你保存的位置。命令会在 JSON 旁生成同名的 `-导入包` 文件夹。

   ```powershell
   .\scripts\convert-direction-research-json.ps1 -InputPath 'D:\交换\方向调研结果.json'
   ```

3. 在 ResearchAtlas 选择 **导入 → 选择目录包**，打开生成的文件夹。在 **挂载到普通分类** 中选择希望放入的上级分类，点击 **预览变更**。核对方向属性、板块正文和关联记录后点 **确认导入**。
4. 如工作区已有同名方向，先看预览是复用还是另建。需要将正文更新到一个确切的已有方向时，在该方向登记原任务并授权板块，再走任务回写，因为更新需要本地对象的 ID、修订号和正文基线。

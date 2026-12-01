# 发给 AI 的 ResearchAtlas 具体选题调研导入模板

把这份文件发给 AI，再告诉它选题名称、所属方向、研究边界和你关心的问题。已有初步方案、实验条件或检索截止日期时，也一并提供。

- **作为新选题导入**。可直接说「请按本模板调研『[选题名称]』，所属方向是『[方向名称]』，返回可直接导入的结果。没有实际附件时只返回一个 JSON。」
- **回写已建好的选题**。先在选题页点 **生成调研任务 → 具体选题调研**，在「选择现有板块的授权与上下文」中勾选 **允许更新**。需要接续原文时勾选 **附上正文**。如果结果要新增文献及实际附件，勾选 **补充文献、引用和证据** 与 **允许新文献附带文件**。点 **登记任务 → 导出任务包**，把任务 ZIP 发给 AI，并说明要回写哪些板块。新登记的具体选题任务已将本文件放在 `specifications/` 中。使用较早导出的任务包时，可将本文件一并发送。

## 给 AI 的调研要求

围绕用户给出的具体选题，明确研究对象、科学问题、可检验假设和适用边界。根据可访问的原始论文、标准或公开资料，说明已有方法、局限、预期差异和证据出处。把拟议创新、实验设计和预期结果写成待验证的方案。暂未找到可靠出处的判断标为待核验，并给出下一步检索方向。

按下面的板块键组织 Markdown。完整调研可填写 14 个科研板块。用户指定部分板块时按指定范围交付。个人笔记和个人兴趣由用户填写。

| 板块键 | 板块 | 调研内容 |
| --- | --- | --- |
| `overview` | 选题介绍 | 研究对象、目标、约束和预期产出 |
| `foundations` | 相关基础知识 | 必要概念、模型、协议或算法 |
| `state_of_art` | 相关研究现状 | 代表方案、假设、数据和已知结论 |
| `frontier` | 前沿进展 | 近期成果、日期、出处及对本选题的影响 |
| `gaps` | 研究缺口与证据 | 已有工作在哪些条件下仍有不足，以及对应证据 |
| `hypotheses` | 科学问题与假设 | 可检验的问题、变量、适用边界和反例 |
| `approach` | 潜在研究方案 | 机制或实验方案、候选实现与取舍 |
| `novelty` | 创新点与相关工作对比 | 和最接近的工作逐项对照，注明尚待验证的差异 |
| `feasibility` | 可行性分析 | 所需知识、数据、设备、时间与实现难点 |
| `validation` | 验证与评价设想 | 基线、场景、变量控制、核心指标与判定标准 |
| `publication` | 发表潜力 | 适合的贡献类型、可补强的证据和相关发表方向 |
| `risks` | 风险与待解决问题 | 不确定性、可能失败的条件和备选方案 |
| `next_steps` | 下一步调研 | 优先阅读、复现及最小验证计划 |
| `synthesis` | 综合分析 | 关键结论、证据强度和下一步判断依据 |

## 生成新选题包

1. 没有实际附件时，只交付一个 UTF-8 文件 `具体选题调研结果.json`。只能回复文本时，发一个完整 JSON 代码块。实际携带附件时，交付一个 ZIP，根目录为 `package.json`，文件放在 `assets/` 等包内目录。
2. JSON 顶层只含 `manifest` 和 `records`。一个选题用 `package_type: "topic"`。批量调研多个选题时用 `"selection"`，`roots` 列出各选题的本地键。每次生成新的 `package_id`，`created_at` 使用实际打包时间和时区。
3. 所有记录使用 `op: "create"` 和唯一的 `record_key`。根记录使用 `kind: "topic"`。可用 `title`、`summary`、`keywords`、`research_as_of` 和 `decision_status: "candidate"` 描述选题。由用户在应用中选择目标方向，因此把方向名称作为调研上下文，并省略选题的 `direction` 字段。分类、方向、工作区 ID 和任务 ID 均省略。
4. 每个有正文的板块写一条 `kind: "section"`。在 `fields` 内填写 `owner`、`owner_type: "topic"`、`key`、`title` 和 `content_status: "draft"`。Markdown 写进同一记录的 `body` 字符串，和 `fields` 同级。没写的板块可省略。新选题会显示模板中尚未填写的板块。
5. 为实际引用的每篇文献建立一条 `reference`。填写题名 `title` 和类型 `type`，可补作者 `authors`（字符串数组）、年份 `year`（整数）、刊物 `venue`、发布机构 `publisher`、`doi`、其他标识 `identifiers` 和原始链接 `url`。`identifiers` 使用标识类型到字符串的对象，例如 `{"arxiv":"实际 arXiv 编号","isbn":"实际 ISBN"}`。没有可核实的编号就省略。DOI 优先填入 `doi`，已有数据中的 `identifiers.doi` 或 `url` 里的无查询参数 DOI 解析链接也可识别。`url` 使用完整的 HTTP 或 HTTPS 链接。
6. 用 `reference_link` 把文献关联到引用它的选题或板块。正文中的可点击引文使用 `[引用文字](ref:local/paper)`，其中 `paper` 是该文献的 `record_key`。从板块正文引用时，在关联的 `from` 中也指向该板块，并填 `from_type: "section"`。同一篇文献只建一条书目，每处引用可分别填写说明。
7. 对可定位的证据，每处新增一条 `reference_evidence`，用 `fields.relation` 指向对应的 `reference_link`。填写 `purpose`，按实际核验结果填写 `locator` 和 `note`。`locator` 中的页码、章节或图表编号用字符串，如 `{"page":"3","section":"实验方法"}`。同一关联中的不同证据分别登记。

### 单文件 JSON 示例

示例文献和页码为合成数据。交付时替换选题、正文、UUID 和时间，按可核实资料填写书目。类型可用 `article`（期刊论文）、`conference`（会议论文）、`preprint`（预印本）、`book`、`standard`、`thesis`、`report` 或 `other`。没有可核实文献时，省略对应的书目、关联、证据和正文链接。

```json
{
  "manifest": {
    "format": "research-topic-package",
    "schema_version": "1.0",
    "package_id": "a0a1222c-0f6b-44a3-9cb5-497888bd6032",
    "package_type": "topic",
    "title": "队列感知的双链路选择",
    "created_at": "2026-11-28T00:00:00Z",
    "source": { "kind": "ai" },
    "roots": [{ "local": "topic" }],
    "records_file": "records.json"
  },
  "records": [
    {
      "record_key": "topic",
      "kind": "topic",
      "op": "create",
      "fields": {
        "title": "队列感知的双链路选择",
        "summary": "比较队列感知策略在突发流量下的尾时延表现。",
        "keywords": ["多链路", "尾时延"],
        "decision_status": "candidate"
      }
    },
    {
      "record_key": "hypotheses",
      "kind": "section",
      "op": "create",
      "body": "## 待验证假设\n\n在两条链路速率接近时，按排队状态选择链路可能降低第 95 百分位时延。需要检验链路速率不对称时是否仍成立。",
      "fields": { "owner": { "local": "topic" }, "owner_type": "topic", "key": "hypotheses", "title": "科学问题与假设", "content_status": "draft" }
    },
    {
      "record_key": "validation",
      "kind": "section",
      "op": "create",
      "body": "## 对照实验\n\n参考[固定轮询的对照方法](ref:local/paper)。控制到达过程和链路速率，记录尾时延、吞吐量及排队长度。",
      "fields": { "owner": { "local": "topic" }, "owner_type": "topic", "key": "validation", "title": "验证与评价设想", "content_status": "draft" }
    },
    {
      "record_key": "paper",
      "kind": "reference",
      "op": "create",
      "fields": { "title": "双链路调度对照研究（合成示例）", "type": "article", "authors": ["示例作者"], "year": 2024 }
    },
    {
      "record_key": "paper_link",
      "kind": "relation",
      "op": "create",
      "fields": {
        "relation_type": "reference_link",
        "from": { "local": "validation" },
        "from_type": "section",
        "to": { "local": "paper" },
        "to_type": "reference",
        "note": "用于说明如何登记对照方法的文献来源。"
      }
    },
    {
      "record_key": "paper_method",
      "kind": "reference_evidence",
      "op": "create",
      "fields": {
        "relation": { "local": "paper_link" },
        "purpose": "对照基线",
        "locator": { "page": "3", "section": "实验方法" },
        "note": "记录固定轮询的配置和对照条件。"
      }
    }
  ]
}
```

### 随 ZIP 导入论文 PDF

使用同一份 JSON 结构，把文件命名为 `package.json`。对每份实际带入的论文 PDF，在 `records` 数组中补充附件和文献附件关联。下例中的 `paper` 引用上方文献。文件路径须与 ZIP 内实际文件对应。有真实 PDF 字节时，程序可计算 `sha256` 和 `size_bytes`，这两项可省略。

```json
[
  {
    "record_key": "paper_pdf",
    "kind": "attachment",
    "op": "create",
    "fields": { "display_name": "paper.pdf", "asset_file": "assets/paper.pdf" }
  },
  {
    "record_key": "paper_pdf_link",
    "kind": "relation",
    "op": "create",
    "fields": {
      "relation_type": "attachment_link",
      "from": { "local": "paper" },
      "from_type": "reference",
      "to": { "local": "paper_pdf" },
      "to_type": "attachment"
    }
  }
]
```

带实际附件的新文献须填写题名和可核对的标识或出处。**DOI 选填**。无 DOI 时，可用其他标准标识、原始文章网页链接，或作者（或发布机构）加发表年份（或刊物）。只有网页或书目信息时，可以返回 JSON 并登记文献 URL。只有正文或书目时省略附件记录。

导入人在已有方向打开 **导入具体选题 → 选择 JSON 或 ZIP**，选定文件后点 **导入**。附件按 SHA-256 复用实际字节，文件改名也可以匹配。同一数据包内的文献具有相同标识或附件时，也会检查重复；书目信息或版本不一致时，可选择复用包内文献、保留哪些附件、另建条目或跳过。复用包内文献时保留候选条目的书目信息，各选题的文献关联保留。已关联的文献可在文献库、选题和方向的资料汇总中查看。

复用本地或包内文献时，系统保留候选条目的书目信息。请为同一篇文献使用一致且可核实的题名、类型、作者、年份、来源网址和摘要。确有不同版本或信息时如实填写，交由导入人选择。若准备跳过的书目仍被保留的正文链接引用，请先调整该处引用，再生成新包。

若本地匹配的文献或同文件附件已归档，导入窗口会提示先取消归档，或者另建、跳过。取消归档是用户明确发起的独立操作，不会因取消后续导入而撤销。

## 回写一个已有选题

先读取任务包内 `context/existing_records.json` 的 `target_fields`，结合目标选题的简介、关键词和调研截止日期确定调研范围。若选了已有文献作为材料，可通过 `read_only_materials` 中的 DOI、其他标识或原始链接定位来源。

收到本机导出的任务 ZIP 时，以包内 `task.json` 的实际授权和基线为准。`context/existing_records.json` 的 `sections` 列出本次选中板块的 UUID、`key` 和标题；`allow_update: true` 且同时列在 `task.json` 的 `scope.update_rules` 中的板块才可回写。`body_file` 是本次附带的原文路径，为 `null` 时表示没有附带原文；若任务要求接续原文，应请用户重新生成任务并勾选「附上正文」，不要猜测或覆盖未知原文。旧任务包可能没有 `sections` 映射，需重新生成任务或请用户补充映射。

无附件的任务结果优先返回一个 UTF-8 JSON。下例演示更新一个板块。填写实际任务 ID、工作区 ID、板块 UUID 和基线，多个获准更新的板块各增加一条记录和对应的 `roots` 引用。

```json
{
  "manifest": {
    "format": "research-topic-package",
    "schema_version": "1.0",
    "package_id": "<新的 UUID>",
    "package_type": "update",
    "title": "队列感知的双链路选择 · 方案调研",
    "created_at": "<实际打包时间，含时区>",
    "source": { "kind": "ai", "task_id": "<task.json 的 task_id>" },
    "source_workspace_id": "<task.json 的 workspace_id>",
    "roots": [{ "local": "validation" }],
    "records_file": "records.json"
  },
  "records": [
    {
      "record_key": "validation",
      "kind": "section",
      "op": "update",
      "id": "<本次授权的验证与评价设想板块 UUID>",
      "expect_revision": 1,
      "expect_body_hash": null,
      "body": "## 验证计划\n\n在同一突发到达过程下比较固定轮询和队列感知策略，逐组报告尾时延、吞吐量和结果波动。",
      "fields": { "content_status": "draft" }
    }
  ]
}
```

实际交付时，从 `task.json` 的 `baseline` 原样复制每条记录的修订号和正文散列。原值为 `null` 时保留 `null`。每个 `body` 写入回写后应保留的完整板块正文。若需新增书目或其他结构化记录，按 `scope.create_rules` 和随任务附带的交换包规范处理。

更新选题简介等属性时，先核对 `scope.update_rules` 中该选题 ID 的 `fields`。按同一结构添加 `kind: "topic"`、`op: "update"` 的记录，`id` 填 `task.json` 的 `target.id`，`expect_revision` 取该选题在 `baseline` 中的修订号。`fields` 只填要更新的授权字段，例如 `{"summary":"经过调研后的选题简介"}`。省略这条记录的 `body` 与 `expect_body_hash`，把它的 `record_key` 加入 `manifest.roots` 的本地引用。

如果任务只要求为原选题新增书目和关联，使用 `package_type: "selection"`，把 `task.json` 的 `target.id` 作为 `manifest.roots` 中的已有对象引用 `{"id":"实际选题 UUID"}`。书目和关联使用 `op: "create"`，关联的 `from` 引用同一选题，`from_type` 填 `"topic"`。保留 `manifest.source.task_id` 和 `manifest.source_workspace_id`，并从原任务回写。

任务授权包含 `reference`、`attachment` 和相应 `relation` 时，可使用上面的文献附件记录格式，连同实际文件一起返回 ZIP。新文献必须关联本次任务目标、获准更新的板块或本次新建的对象；附件必须关联本次新建的文献。若从原选题直接关联新文献，关联记录的 `from` 写 `{"id":"<task.json 的 target.id>"}`、`from_type` 写 `"topic"`，并在 `manifest.roots` 中增加同一个 `{"id":"<task.json 的 target.id>"}`。板块更新的原有根引用仍要保留。匹配到本地已有文献时，任务只读复用该文献和已有附件；要导入新附件，可在冲突提示中选择另建文献。未授权附件的旧任务需要重新生成，不能通过返回包扩大权限。

导入人在原工作区打开 **提示词 → 调研任务历史 → 回写结果**，选择文件，然后在导入窗口点 **回写结果**。若期间改过授权板块正文，重新生成任务，使用新的基线。只需填写一个板块时，也可让 AI 返回一个 Markdown 文件，在目标板块使用 **导入 Markdown** 核对并保存。

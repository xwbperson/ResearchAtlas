# 数据包示例

这两个目录可以直接作为包读取，也可以将内部文件按相对路径压入 ZIP，`manifest.json` 和 `records.json` 放在根目录。所有名称、证据页码和分值均为合成测试数据。

## 最小新增方向包（A35）

`最小方向包示例/` 对应 08 §5。选择普通分类作为挂载位置，应创建一个方向、一个选题，并匹配方向模板中的 `overview`。包内三个记录均为 `create`，无来源任务。

## 方向快照（A19、A42、A61）

`方向快照往返示例/` 包含 16 条记录。将它导入默认模板不同的工作区，预览时选择采用来源内容模板和当前评估。

| 检查对象 | 预期数据 |
| --- | --- |
| 方向内容 | 自定义模板 v2。两个跟踪键中一个为 `organized`，完成度 50%。 |
| 方向评分 | 当前评估为较早的 6 分，较新的评估为 8 分。两份原始评分快照都是 v1。 |
| 文献与证据 | 同一 `reference_link` 下有第 3 页和第 9 页两条独立证据，文献阅读板块有零字节正文。 |
| 附件关联 | 方向使用“实验输入／建立测试基线”，`frontier` 板块使用“复现材料／复核实验步骤”。两条关系都指向同一个 `example.txt`，实际存储 43 字节。 |

## 同一份纯新增结果的两个入口（A58）

设 A 的原任务已授权在快照示例的方向下增加选题。下面两段分别是结果包的两个文件。测试时预置与示例相匹配的原任务上下文。真实任务使用应用导出的标识。

`manifest.json`

```json
{
  "format": "research-topic-package",
  "schema_version": "1.0",
  "package_id": "b23e2eb9-0e5b-4b74-9226-b3aaadbad791",
  "package_type": "direction",
  "title": "在既有方向下新增选题（任务结果示例）",
  "created_at": "2026-11-26T01:00:00Z",
  "source": {
    "kind": "ai",
    "task_id": "8915939b-c1d5-4b92-bc96-1b7521a300c5"
  },
  "source_workspace_id": "8d62ccfe-02a5-5ecc-9760-a45ff584ab1c",
  "roots": [
    {
      "id": "f98a77df-07f1-5c4d-9bf7-e8f18cf7ca7b"
    }
  ],
  "target_hint": null,
  "records_file": "records.json",
  "omitted": []
}
```

`records.json`

```json
{
  "records": [
    {
      "record_key": "new_topic",
      "kind": "topic",
      "op": "create",
      "fields": {
        "title": "新增选题回流测试",
        "direction": {
          "id": "f98a77df-07f1-5c4d-9bf7-e8f18cf7ca7b"
        }
      }
    }
  ]
}
```

在 A 选择“回写原任务”，应在原方向新增一个选题。把原包交给具有相同方向 ID 的 B，默认回写应报 `WORKSPACE_MISMATCH`。若用户要在 B 使用这个选题，改选“作为普通新增包导入”，将根和选题的主方向映射到同一个明确选择的目标方向，重新预览后提交。两个入口读取相同的包字节。

## 模板版本冲突与再次导出（A62）

1. 取快照包中 `score_template_v1` 的 ID 和维度定义作为来源 T/v1。在 B 的测试工作区预置同 ID 的本地 T/v1，将其维度权重设为 2。再预置 T/v3，完整维度定义采用样例原值（权重 1）。
2. 导入样例，明确选择等价的本地 T/v3 并采用源当前评分。查看两条评估，各自的本地 `template_version` 为 3，原 `template_snapshot.version` 为 1。
3. 从 B 重新导出完整方向包，以新 `package_id` 和新文件清单写出 T/v3。将新包导入没有 T/v1 的 C 并采用源当前选择。C 应能定位本地 T/v3，按保留的原始维度重算 6 分和 8 分。

A42 的显式 null 和省略指针变体、A61 的单关联清除变体，分别使用独立测试输入。凡修改包内容，均分配新 `package_id` 并重新计算文件清单。

本目录可用于静态核对 JSON、引用、版本、文件字节及 SHA-256。A19、A35、A42、A58、A61、A62 的运行结果在实现导入器后记录。

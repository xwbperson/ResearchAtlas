# ResearchAtlas 命令行接口

应用安装目录提供 research-cli.exe。读取或写入前，用 --workspace 指定工作区根目录。--json 在标准输出返回一个 JSON 对象，批次 ID 可用于查询或重试。

## 日常操作

| 目标 | 命令 |
| --- | --- |
| 创建、查看或检查工作区 | workspace create、workspace info、workspace home-activity、workspace doctor |
| 分类、方向和具体选题的范围统计与概览 | workspace research-overview --id <UUID> |
| 普通分类、方向和具体选题 | category tree、category create、category tree-move-preview、category tree-move-apply、category convert、topic list、topic create、topic similar |
| 正文 | section list、section get、section set-content |
| 搜索 | search query、workspace rebuild-index |
| 文献和科研资源 | reference add、reference catalogue、reference candidates、reference connections、reference link、reference link-many、reference_evidence add、reference bibliography-preview、reference bibliography-import、reference bibliography-export、resource add |
| 附件和关联 | attachment add、attachment export、relation graph |
| 评分 | evaluation add、evaluation history、evaluation detail、evaluation set-current、evaluation overview --role direction、evaluation compare、evaluation rank-changes |
| 调研提示词和任务 | prompt render、task preview、task create、task export、task history、task list、task get |
| 交换和备份 | import inspect、import preview、import apply、export package、export html、workspace backup、workspace backup-inspect、workspace restore |
| 历史与维修 | history list、history get、history body、history restore-body、history import-list、history import-detail、history preview-undo、history undo、workspace repair-preview、workspace repair-apply、workspace repair-schema |
| 接口规范 | schema version、schema export --name records、workspace specifications-status、workspace refresh-specifications |

在 PowerShell 中用 --input 传入 UTF-8 JSON 文件。--input - 从标准输入读取 JSON。批处理命令使用对象 ID 和修订号。首次登记资源说明需要显式传入空散列。

`workspace specifications-status` 只读检查工作区内置的 AI 说明和规范，报告当前、缺失、旧版或修改过的文件。`workspace refresh-specifications` 直接更新当前程序提供的文件；修改过或版本未知的原文件先保存到 `specifications/user-preserved/`，原 `AGENTS.md` 会在新说明中列出，`AGENTS.local.md` 不会被覆盖。可通过 JSON 的 `operation_id` 指定幂等操作 ID，更新由工作区事务日志保护。完整备份包含保留的原说明及存在时的 `AGENTS.local.md`。

`workspace research-overview` 返回下级方向及选题数量、直接关联的资料数量、已设为当前的评分和调研板块摘要。方向概览还返回各直属选题的当前评分、维度原始值及文献数量：每个选题统计其自身和所属板块关联的不同文献，同一文献多处引用只计一次。默认排除归档的选题、板块、关联及文献。需要计入归档子项时，可在 JSON 请求中传入 `include_archived: true`。

`category tree` 按层级顺序返回记录，父节点紧接其完整子树，同级按排序值和规范化名称排列。可用 JSON 中的 `root` 和 `depth` 限制范围，`include_archived: true` 纳入归档节点。

`category tree-snapshot` 返回整棵分类树及其内容标识 `stamp`。后续请求可复用相同的 `include_archived` 并把上次 `stamp` 传入 `known_stamp`。对应的节点和修订未变化时，`items` 为 `null`，客户端可继续使用已读的树。范围或节点发生变化时，`items` 返回当前完整列表。

`topic similar` 接收 JSON 中的 `title`、可选 `exclude_id` 和 `limit`，也可用 `--title` 指定名称，只读返回名称相同或字面相近的现有选题、完整路径、归档标记及总数；结果还包含检查时的 `workspace_revision`。名称比较包含 Unicode 规范化和大小写处理；去除标点及空白后不足 4 个字符或超过 256 个字符的名称只检查规范化后的完全相同。近似匹配是字面提示，并非语义去重。不会自动合并或阻止跨方向创建，同方向同名仍由写入校验拒绝。

`reference candidates` 接收 `fields`（至少包含题名，可包含 DOI、`identifiers`、URL、作者及年份），按标准标识、来源链接或题名与作者/年份查找可能重复的文献。编辑已有文献时可用 `exclude_id` 排除该文献自身。响应提供匹配原因、候选记录、可选 `owner_id` 下已有的关联、`workspace_revision` 和分页 `next_cursor`；归档记录也会列出。候选仅供人工判断，不会自动修改书目。后续写入可用 `reference update` 或 `batch apply` 和该工作区修订共同检查并发变化。

来源 URL 须为有效的 HTTP 或 HTTPS 地址。文献手动查重和纯新增导入使用同一解析及比较规则：协议与域名归一，路径、查询参数及片段区分大小写；同 URL 属于人工判断的候选，不作为自动复用的唯一依据。解析只在本地进行。

`doi`、`identifiers` 对象中的 `doi` 和 `url` 中不含查询参数的 `doi.org` / `dx.doi.org` 解析链接使用同一规范化规则。接受裸 DOI、`doi:`、`doi.org/`、`dx.doi.org/` 及对应 HTTP(S) 链接；解析链接解码百分号编码，忽略片段。读取旧索引时兼容带前缀、编码的 DOI 和原先只保存网址的条目，匹配前重新核对文献字段。`workspace rebuild-index` 会同时重建搜索及文献标识索引，不修改书目元数据。

纯新增导入或任务回写遇到已归档的文献、同散列附件或附件关联时，`REFERENCE_REVIEW_REQUIRED` 的候选 `archived_records` 给出待处理对象的 `id`、`kind` 和 `revision`。需要复用的文献关联本身已归档时，`REFERENCE_LINK_ARCHIVED` 提供关联的 `id`、`revision` 和 `record_key`。可由用户明确发起独立 `batch apply`，使用各自修订执行 `archive` 且 `archived: false`，再重新生成导入计划；也可在允许时另建或跳过。取消归档不是导入的一部分，不会随取消导入回滚。

`relation graph --root <对象 UUID>` 读取中心节点的 1–3 跳关系。JSON 参数 `node_types` 限制邻域节点类型，省略时使用默认类型。可结合 `relation_types`、`include_attachments` 和 `include_archived` 使用。中心节点始终保留，连线返回关系 ID、说明、来源和修订号。

需要查找图谱中心时，可用 `search query` 并通过 JSON 参数 `kinds` 传入允许的对象类型数组。类型筛选先于分页，继续读取时保持类型和归档选项一致。

`prompt render` 可在 JSON 中传入 `target_id`、临时变量 `values` 和 `include_constraints`。可选 `context` 支持 `include_topics`、非个人板块 ID 数组 `sections`、`include_content_template`、`include_score_template` 及 `include_specifications`。响应的 `text` 是可直接复制的全文，`included_context` 列出已带入的内容。

`task preview` 在不登记任务的情况下返回将使用的授权、提示词和上下文文件清单。将同一份任务参数连同响应中的 `operation_id` 与 `plan` 交给 `task create`，即可确认登记。若实际上下文与预览不一致，需重新预览。

回写结果返回 `TASK_SCOPE_VIOLATION` 时，若可定位单条包内记录，`details.record_key` 提供其记录键。用户确认排除后，把该键加入 `skip_records`，重新预览。若保留项仍依赖已排除项，`INVALID_PACKAGE` 会在 `details.record_key` 和 `details.excluded_dependency_key` 中报告两条记录的键。

可在 `task preview` 和 `task create` 的 JSON 参数中使用 `update_target_fields`。例如 `"update_target_fields":["summary","research_as_of"]` 授权更新当前方向或具体选题的简介及调研截止日期。还可选择 `title_en`、`keywords`。省略该参数或传入空数组时只读提供这些属性。

使用 `include_evaluations: true` 时，可通过 `score_templates` 为获准生成候选评估的对象类型指定版本，例如 `"score_templates":{"direction":{"id":"实际评分模板 UUID","version":2}}`。`topic` 用于具体选题。通过 `template list` 获取 ID 和版本。省略某种类型的选择时采用内置默认模板。

```powershell
$cli = 'C:\路径\到\research-cli.exe'
$workspace = 'D:\科研工作区'
& $cli --workspace $workspace --json workspace info
& $cli --workspace $workspace --json category create --role branch --title '无线网络'
& $cli --workspace $workspace --json import inspect --path 'D:\交换\方向包.zip'
& $cli --workspace $workspace --json import preview --input 'D:\交换\导入选项.json'
& $cli --workspace $workspace --json import apply --input 'D:\交换\导入确认.json'
& $cli --workspace $workspace --json export html --path 'D:\交换\科研报告.html'
```

import inspect、import preview 和 import apply 支持单文件 JSON、ZIP 或目录。单文件布局以 manifest 和 records 为根字段，ZIP 中采用此布局时文件名为 package.json。内嵌正文使用记录顶层的 body。携带 PDF 时用 attachment 及 attachment_link 关联至 reference，再通过 reference_link 将文献和具体选题关联。

在已有方向下从 JSON 或 ZIP 导入纯新增选题时，JSON 参数可传 topics_only: true 和目标方向 UUID target_parent_id。如需选择部分选题或通用包中的部分方向，可在 selected_roots 数组填写包内 record_key。预览和确认提交使用同一组参数。

纯新增包也可使用 `unclassified_kind: "category"` 将分类或方向根节点放入“未分类”，或使用 `unclassified_kind: "topic"` 将选题根节点放入“待归类选题”。该选项不能与 `target_parent_id` 或 `mount_at_root` 同时使用，也不能用于更新、快照或原任务回写。所需暂存节点与导入内容同事务创建；预览不写入工作区，失败时整体回滚。多根记录须属于所指定的同一种结构类型。重复导入时，若包外根对象的新映射与已导入对象实际所在位置不符，将返回 `IMPORT_MAPPING_CONFLICT`，不会静默改挂或伪称已导入到新位置。

纯新增选题通过通用入口或 topics_only 导入时，选题关联的文献采用相同匹配规则。新增带 PDF 的书目需要题名和可核对的标识或出处，DOI 可省略。出现 REFERENCE_REVIEW_REQUIRED 时，依据 error.details.conflicts 按包内 record_key 在 reference_choices 中填写 reuse、separate 或 skip 选项，再用同样参数重新预览。复用选项需提供候选文献 id，并用 keep_incoming_pdfs 指定是否保留来源 PDF 版本。跳过文献须满足正文和评估的引用约束。

文献冲突中的本地候选和包内候选提供 `differences` 字段名列表，包括双方均填写但不一致的类型、来源网址、摘要及其他书目信息。长摘要通过 `abstract_excerpt` 返回前 1200 字，`abstract_truncated` 标明截断。网址按标准解析结果比较，摘要忽略空白排版差异并区分大小写；`other` 类型及未填写的字段不单独构成冲突。复用不合并来源新增或不同的书目字段。

为将交互选择绑定到实际查看的内容，可把 `import inspect` 返回的 `fingerprint` 填入后续预览和提交参数 `expected_package_fingerprint`。发生文献冲突时，错误详情也给出 `package_fingerprint` 和 `workspace_revision`；填写处理方式后，把该修订放入 `reviewed_reference_revision`，并在预览和提交时保留同一组参数。源包发生变化会返回 `SOURCE_CHANGED`，所核对的工作区发生变化会返回 `PLAN_STALE`，均需重新核对。上述两个基线字段对旧客户端为可选；无论是否提供，提交仍需通过最终计划指纹校验。桌面端会自动使用这两个基线。

在查看快照差异后指定 `snapshot_fields`、采用内容模板或当前评估时，也可将查看结果中的 `workspace_revision` 放入 `reviewed_snapshot_revision`，在重新预览和提交时保留；工作区发生变化则返回 `PLAN_STALE`。该字段对旧客户端可选，桌面端会在已有差异核对结果时自动传入。更改导入范围、目标或映射后应重新查看差异，再指定来源字段。

普通分类和选题方向未指定内容模板时默认使用目录结构模板。标准包若只包含这些节点的 create 记录，预览与提交只建立节点和归属。包内选题、板块和正文按记录导入。具体选题的默认空板块和刚应用模板的空板块没有正文文件。首次写正文时，在当前 expect_revision 外显式传入 expect_body_hash 为 null。

导入选项文件包含包的 path 及所选范围。确认文件在同样的选项中增加预览返回的 plan。保留此次使用的 operation_id 以便在响应丢失时无重复重试。查看对象正文时使用返回的 revision 与 body_hash。批次冲突需要基于当前数据重新预览。

如需核对单条预览，给 `import preview` 传同一份导入选项、原 `plan` 和 `review`（包内记录键）。结果提供字段值、正文片段及散列和当前评估差异。它不会改变预览选区。遇到同 ID 和版本的模板冲突时，错误会列出本地等价版本。可通过 `template_map` 选择等价版本，或在 `copy_templates` 中指定要以独立身份保存的来源模板记录键。分类或方向包可用 `mount_at_root: true` 把选中根挂到工作区根目录。

`history import-list` 列出已提交导入。可用 `--limit` 控制页长，并在 JSON 中将返回的 `next_cursor` 作为 `before_operation` 请求下一页。`history import-detail --operation-id <UUID>` 返回对应批次的回执 `receipt`、处理结果及本地映射。由调研任务提交的批次可通过回执中的 `task_id` 对照原任务。用 JSON 参数 `roots_only: true` 可只返回本次导入范围内标记为根对象的包内记录。`total` 是批次总数，`matched_total` 是当前筛选总数。下一页用 `offset` 接收返回的 `next_offset`。较早的批次可按完整范围读取。确认撤销前先执行 `history preview-undo`。

`history list` 可通过 JSON 中的 `record_id` 读取一个对象的历史。各条记录的 `operation_source` 表示本次操作来源，包括 `manual`、`import`、`ai`、`external_edit`、`undo`、`repair`。早期未记录来源的操作返回 null。使用 `history body` 并在 JSON 中提供 `operation_id` 和 `record_id` 可取回该次变更前经散列校验的正文及操作来源。

`history body-by-hash` 按 `record_id` 和 `body_hash` 查找并校验原历史正文，使用 `--input` 提供 JSON。结果为 UTF-8 正文字符串，未保存该历史版本时为 null。

恢复单份正文使用 `history restore-body`。`batch_id` 指定包含该历史正文的原操作，`record_id` 指定对象，`expect_body_hash` 为当前已核对正文的 SHA-256，未登记时显式传入 null。可提供 `operation_id` 作为本次恢复的唯一编号。应用在同一事务内检查当前正文和磁盘散列，按历史记录的 SHA-256 原样恢复正文，包括 UTF-8 BOM 和原有换行。当前正文变化时返回 `BODY_CONFLICT`，须重新核对后重试。仅元数据变化可以继续恢复，最新标题等字段会保留。正文已经一致时返回 `changed: false`。

HTML 报告的 `scope` 可通过 `--input` 提供，沿用 `export preview` 的选区和内容字段。随行附件写入同目录的 `报告名.html.assets`。移动报告时一起移动附件目录。

`export preview` 接受目标 `format`，返回该格式的文件数、体积、个人笔记、附件和遗漏项。单文件 Markdown 或 HTML 的随行附件链接取决于最终文件名，预览按上限估算。CSV 和 JSON 各生成一份清单，JSON 的正文放在 `markdown` 对象中，以记录 ID 索引。将预览返回的 `plan` 与相同格式、范围和限额一并传给导出命令可核对预览基线，实际内容有变化时需重新预览。

在 Markdown、HTML、CSV 或 JSON 阅读输出中，用 `scope.evaluation_details: true` 附上评分理由和结论，并在同时纳入文献时附上依据。关闭详情时，CSV「评分结论」列留空，JSON 保留数值并省略理由、结论和证据引用。标准交换包的评估记录遵循包内选区。

导出评估清单时可在 Markdown 或 CSV 请求中设置 `scope.evaluation_list: true`。`scope.roots` 提供至少一个选题方向或具体选题的 UUID。输出按 UUID 在 `roots` 中首次出现的顺序列出研究对象，并保留完整分类路径。附带评分依据的文献需要同时开启 `scope.references` 和 `scope.evaluation_details`。

`export markdown-objects` 按对象输出 Markdown，将同一对象的板块合入一个文件。`export markdown-sections` 为板块单独生成页面。两种命令的 `--path` 均为尚未使用的目录，从输出中的 `index.md` 可以访问各页及附带资料。预览时在 JSON 请求中给 `export preview` 传入 `format: "markdown_objects"` 或 `"markdown_sections"`，可核对页面数、附件数和总字节数。

常规 ZIP 或目录包支持 `scope.history: true` 和 `scope.specifications: true`。前者将所选对象的修订清单写入 `reports/history.json`，可用的旧正文写入 `reports/history/`。这些文件供核对，导入不会把它们登记为工作区历史。默认排除曾标为个人的历史正文，显式设置 `scope.personal: true` 可一并纳入。后者附带实际版本的 JSON Schema 和本命令说明。两项默认关闭。

导出 AI 增量更新底稿时，在 `export preview` 或 `export package` 的 JSON 请求中设置 `scope.update_bodies: true`，并在 `scope.roots` 写入所选板块、科研资源或自定义提示词的 UUID。包支持 `zip` 和 `directory`。个人板块需要显式设置 `scope.personal: true`。预览返回 `update_targets`，包内 `README.md` 说明如何引用修改后的正文并导回原工作区。

分类树批量移动先用 `category tree-move-preview --input`，在 JSON 的 `move` 中提供 `ids` 和 `parent_id`。如需指定顺序，可加 `anchor`，其中 `id` 为目标父级的同级参照，`side` 为 `before` 或 `after`。移入未分类时使用 `unclassified: true`，`parent_id` 为 null 且不提供 `anchor`。分类或方向会进入“未分类”，具体选题会进入其下的“待归类选题”。确认时用 `category tree-move-apply --input` 提交同一个 `move`，并传入预览返回的 `plan` 及 `expect_workspace_revision`。

回收站恢复可用 `batch preview` 提交 `action: "restore"`、对象 ID、当前 `expect_revision` 及可选 `descendants`。默认使用原位置。传入 `parent_id` 可指定合法新上级，传入 `to_root: true` 可恢复分类或方向到工作区根目录，也可恢复附件文件夹到所属对象的附件根目录。确定选区后用 `batch apply` 传入预览返回的 `expect_workspace_revision`。

恢复选题到新的主方向时，若同批要恢复的交叉关联已指向该方向，返回 `RESTORE_DIRECTION_CONFLICT`。可选择其他恢复位置，或将 `details.relation_id` 作为 `keep_in_trash_relation_id` 随原参数提交，使该关联继续留在回收站。`topic restore` 和批量恢复均接受该参数。

`record list` 的 JSON 参数 `deleted_only: true` 与 `trash_roots_only: true` 同时启用时，按删除时间倒序分页列出各批上层对象。将 `next_cursor` 传给下一次查询。若分页位置已经被恢复或清理，收到 `PLAN_STALE` 后重新读取第一页。

附件文件夹通过 `batch apply` 创建、改名和移动。创建使用 `kind: "attachment_folder"`，字段包含 `owner_id`、`owner_type`、`title` 及可选 `parent_folder_id`。移动使用 `action: "move"`，将 `parent_id` 设为合法上级文件夹 ID 或 `null`（所属对象的附件根目录）。

删除附件文件夹使用 `action: "delete"` 和 `attachment_disposition`。`move_to_parent` 将所选文件夹及其子文件夹中的附件关联移到上级。`unlink` 将这些附件关联与文件夹一同移到回收站。通过 `batch preview` 查看 `folder_count`、`attachments` 和 `destination`，再携带该预览的 `workspace_revision` 作为 `expect_workspace_revision`，设置操作的 `confirmed: true` 并提交。两种方式均保留附件原件及其他对象的关联。

批量另存使用 `attachment export-many`，请求提供 `owner_id`、所选附件关联的 `link_ids`，以及尚未使用的输出目录 `path`。重名文件自动编号，输出前会校验字节。

为科研资源追加附件时，将 `attachment add` 的 `owner_id` 指向资源记录。可同时将 `folder_id` 指向该资源自己的逻辑文件夹。创建的附件关联使用 `from_type: "resource"`。方向或选题对资源的引用备注保存在对应 `resource_link` 的 `note` 字段中。

使用 `batch apply` 更新附件资料，目标为附件记录的 `id` 和 `expect_revision`，可编辑 `display_name`、`description`、`source_note`、`tags`。这些字段作用于共享附件记录。需要编辑某处显示名、用途或备注时，更新该处 `attachment_link`。`attachment location --id <附件ID>` 校验资产状态、大小和 SHA-256，成功时返回受管原件的 `path`。请仅查看或复制受管原件。

使用 `attachment references --id <附件ID>` 查看结构化关联、当前 Markdown 正文、持久草稿中的引用及扫描警告。`attachment delete` 或 `batch apply` 中的附件删除操作需要 `confirmed: true`、附件的 `expect_revision`、预览的 `attachment_usage_token`，以及同一预览的 `workspace_revision` 作为 `expect_workspace_revision`。提交前会重新核对引用。回收站中的附件可用 `attachment restore --id <附件ID>` 及当前 `expect_revision` 恢复，已有引用可再次访问原件。

使用 `attachment version-preview --id <附件ID> --path <文件>` 查看当前内容、候选文件 SHA-256 和引用范围。`attachment version-apply` 接受所选文件的 `path`、原样传回的 `plan`、`confirmed: true` 和可选 `operation_id`。提交更新同一附件 ID 指向的内容，所有已有名称和用途关联继续使用该 ID。旧字节随修订保留。可用 `history preview-undo` 和 `history undo` 撤销该操作，撤销前会校验旧文件字节。

`history trash-purge-preview --batch-id <删除批次ID>` 预览永久清理记录。`history trash-purge-apply` 需要该批次、`expect_workspace_revision` 和 `confirmation: "永久清理"`。随后可通过 `attachment reclaim-preview` 查看无记录或历史依赖且散列校验通过的附件文件。`attachment reclaim-apply` 接受预览的 `plan`、从清单中选择的 SHA-256 数组 `selected`、确认文字 `confirmation: "释放空间"` 以及可选幂等 `operation_id`。提交会再次核对工作区、依赖和实际字节。结果记录释放的字节数和原资产审计记录，恢复副本在事务完成后清理。

使用 `relation materials` 读取资料关联。`owner_id` 可指向普通分类、方向或选题。默认读取该对象及其调研板块，方向还汇总直属选题及其板块。指定 `direct_only: true` 时只返回该对象直接关联的资料，`owner_id` 也可以是板块、文献或资源。`to_types` 可选 `attachment`、`reference` 或 `resource` 的数组。响应 `items` 中的每项包含 `link`、`to`、实际 `owner`、从查询对象起算的 `owner_path` 和附件的 `availability`。同一个共享对象可能对应多条关联。默认隐藏归档的下属选题、板块、关联和目标，可用 `include_archived: true` 查看。翻页将 `next_cursor` 传给 `cursor`，并保持其他筛选条件一致。若翻页期间返回的 `workspace_revision` 改变，从第一页重新读取。

`reference link-many` 接受 `owner_id`、`reference_ids` 数组和可选的 `operation_id`。提交时检查目标及上级的归档状态，按同一事务为可用文献补充关联。`data.created` 返回新增关联 ID，`existing`、`archived_links`、`archived_references` 和 `unavailable` 返回对应的文献 ID。归档的文献和关联须通过独立操作取消归档。

`search query` 可在 JSON 中传入 `query`、`kind`、`scope_id` 及 `include_archived`。分类记录还可用 `role` 区分 `branch` 和 `direction`。指定分类范围时会查找树内记录及其实际关联的文献、资源、附件，并包括这些文献或资源下的附件。共享资料按对象 ID 去重。附件匹配关联显示名时，该名称可出现在 `excerpt`。用返回的 `next_cursor` 请求下一页，并保持筛选条件一致。

`task history` 分页列出调研任务摘要，可用 `--query` 检索对象名称、任务种类或任务 ID。用 `--limit` 控制页长，将 `next_cursor` 传给 `--cursor` 读取下一页。可在 JSON 请求中提供 `status`（`open`、`closed` 或 `cancelled`）。使用 `task get --id <任务 UUID>` 读取单个任务的授权、提示词和成功批次。

`evaluation history --owner-id <对象 UUID>` 分页读取历史，按登记时间倒序返回，`current` 单独提供当前选用的记录。用 `next_cursor` 继续读取下一页。`evaluation detail --id <评估 UUID>` 返回评分快照、原始评分、计算结果和可用的文献标题。基于旧评估追加候选时，可使用 `supersedes_id` 指向同一对象的来源评估。

`evaluation rank-changes` 使用 JSON 中的 `ids` 指定同层级研究对象。可用 `baseline` 选择返回的评分变更批次修订号，默认比较最近一次变更前与当前的名次。若需与比较页面保持同一数据状态，用 `expect_workspace_revision` 传入 `evaluation compare` 返回的工作区修订号。

`evaluation overview` 可通过 JSON 的 `owner_ids` 只查询指定方向或选题的当前评估。仍须用 `role` 指定 `direction` 或 `topic`。省略 `owner_ids` 时读取同类型的全部当前评估，传入空数组时返回空结果。

用 `reference bibliography-preview --path 文献.bib` 或 `--path 文献.ris` 预览。提交时给 `reference bibliography-import --input` 传入含 `path` 和预览返回的 `plan` 的 JSON，可加 `operation_id` 用于重试。`reference bibliography-export` 按 `--path` 扩展名导出 BibTeX、RIS 或 CSV 清单，默认导出活动文献。也可用 JSON 的 `ids` 指定文献 UUID，或使用 `--include-archived` 纳入归档文献。

若书目预览返回 `REFERENCE_REVIEW_REQUIRED`，`details.conflicts` 列出本地候选或文件内候选，`details.source_fingerprint` 标识本次核对的源文件，`details.workspace_revision` 是当时的工作区修订。使用 JSON `--input` 再次调用预览，传入相同 `path`、`source_fingerprint`、`reviewed_revision`（即该工作区修订）和以 `record_key` 为键的 `reference_choices`。每项可选 `{"action":"reuse","id":"本地文献 UUID","keep_incoming_pdfs":true}`、`{"action":"reuse_package","record_key":"文件内候选键","keep_incoming_pdfs":true}`、`{"action":"separate"}` 或 `{"action":"skip"}`；冲突可能分批返回，累计选择后继续预览。提交时须使用相同的 `reference_choices` 和 `source_fingerprint`，并传入最终预览的 `plan`。文件变化返回 `SOURCE_CHANGED`，工作区变化返回 `PLAN_STALE`，均须重新核对；已归档的候选应先单独取消归档。

此前导入的文献已删除或不可用时，`IMPORT_MAPPING_CONFLICT` 若携带 `reference_skip_supported: true`，同样返回来源指纹和工作区修订，可对其 `record_key` 选择 `skip` 后继续导入其他条目。

`reference catalogue` 在分页前应用 `query`、`type`、`year`、`reading_status`、`verification_status`、`source`、`owner_id` 及 `include_archived` 筛选。可以用 `--source` 按工作区内记录的录入来源筛选，例如 `manual`、`import` 或 `ai`。`owner_id` 可指定调研板块，默认筛选直接关联。请求设 `include_related: true` 时，范围包含当前对象及其板块，方向还包括直属选题及其板块，按文献 ID 去重。按已归档的对象或归档分支下的对象筛选时，需设 `include_archived: true`。`reference connections --id <文献 UUID>` 返回每处关联的真实所有者、路径及独立证据数。传入 `owner_id` 可只读取该所有者与文献的直接关联。两个查询均可传入 `cursor` 继续读取。

工作区完整备份保留身份、已保存正文、已落盘草稿和调研任务。`workspace backup-inspect --path <备份 ZIP>` 读取备份清单，返回工作区身份、修订、文件数、草稿数量 `draft_files`、解压体积和 `plan`，无需指定工作区。含草稿的备份使用备份格式 v2，v1 备份也可恢复。用 `workspace restore --backup-file <备份 ZIP>` 恢复时，通过全局 `--workspace` 指定尚未创建或已有的空目录。可用 `--input` 提供含 `plan` 的 JSON，确认恢复的是预览过的备份。正式恢复会校验文件和数据库。若要独立维护恢复出来的数据，加上 `--independent`，以目标目录名及新工作区 ID 建立副本。科研记录和历史会保留，副本不继承原调研任务及授权。

快照完整性检查失败时，使用 `BACKUP_INCONSISTENT` 的 `details.issues` 查看报告。收到 `RESTORE_OPEN_FAILED` 时，工作区目录已经写入。可通过 `details.path` 重新打开该目录，`details.open_error` 提供打开失败的原因。

`workspace doctor` 检查工作区数据库缺表，并报告 `WORKSPACE_SCHEMA_INCOMPLETE` 及 `missing_tables`。元数据表缺失时，诊断响应使用工作区清单中的 `workspace_id`，`workspace_revision` 为 `null`。仅缺少 `workspace_settings` 时，若没有未完成事务，操作历史中没有保存科研约束或永久清理的记录，且数据库完整性和外键检查均通过，可用 `workspace repair-schema --confirmed` 补建。修复前会在 `.workspace` 下保留 SQLite 副本，重新核对副本的工作区身份、修订、缺表状态及数据库完整性。修复结果包含副本路径 `database_backup` 和散列 `database_backup_sha256`。若诊断显示无法补建，请从正常的完整备份另行恢复。

原事务已处置、仍需修复独立文件时，`workspace info` 和 `workspace doctor` 的 `recovery_check_pending` 为 `true`。文件修复后可运行 `workspace verify-recovery`，程序在独占锁内复查完整性。返回 `healthy: true` 且 `recovery_check_pending: false` 后即可继续普通写入。

已有 Markdown 位于板块或科研资源的预定路径时，可用 `section review-disk-body --id <UUID>` 或 `resource review-disk-body --id <UUID>` 核对正文、修订和 SHA-256。确认后运行同一命令组下的 `adopt-disk-body --input -`，传入 `id`、`expect_revision` 和 `sha256`。只有尚未登记正文且修订与散列都符合时才登记。该操作保留原文件字节。

`workspace info` 的 `indexes_available` 表示搜索索引和文献标识索引的表结构均可用。用 `workspace doctor` 的 `search_index_needs_rebuild` 进一步检查搜索索引是否缺失记录。搜索返回 `INDEX_UNAVAILABLE` 时，可执行 `workspace rebuild-index`。重建保持业务修订，`unavailable_bodies` 列出未纳入索引的正文所属对象。

选题交换包中的更新受来源工作区和对象修订约束。原任务回写还受本地持久任务中的授权及基线约束。纯新增结果可以显式选择普通新增，重新选择父级并确认包外引用映射。

协议结构见同目录的 package.schema.json、manifest.schema.json、records.schema.json 和 task.schema.json。应用在结构校验后检查对象关系、工作区身份、文件路径和散列。examples 目录中的名称、研究文本和评分是合成数据。

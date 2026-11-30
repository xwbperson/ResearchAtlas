# ResearchAtlas 工作区操作说明

本工作区由 ResearchAtlas 管理，包含科研分类、选题方向、具体选题、调研板块、文献、附件及评估。使用 GUI 或安装目录中的 `research-cli.exe`；先运行 `research-cli.exe --help`，读写时通过 `--workspace` 显式选择此目录。此文件由应用维护；如存在同目录的 `AGENTS.local.md`，同时阅读其中的用户自定义说明。

先用 `workspace info`、`category tree`、`topic list`、`section list`、`reference catalogue` 和 `template list` 查询已有对象及模板，不根据名称猜测 UUID。普通分类和方向由 `category create` 创建，具体选题由 `topic create` 挂到选题方向。详细参数、JSON 输入和并发规则见 `specifications/CLI.md`；`schema version` 和 `schema export --name records` 可查询当前程序内置的机器可读规范。

通过 `section get` 读取板块和基线，以 `section set-content` 写入完整 Markdown 时核对对象修订和正文散列；首次登记正文须显式使用空基线。批量修改和导入先校验范围、依赖和冲突，再按同一计划提交。历史、归档、删除、恢复和附件操作使用对应接口，不直接改写数据库或受管文件。

`content` 和 `prompts` 中已登记的 Markdown 可用外部编辑器编辑；`workspace.json`、`data`、`assets`、`history` 和 `.workspace` 由应用维护。不要直接编辑这些结构化数据或资产。个人笔记和大型附件默认不发送给外部 AI，导出前由用户核对范围。AI 生成的书目及结论保持待核验，不猜测来源。

`specifications/` 包含交换包及任务 Schema、CLI 说明、数据包示例和具体选题调研模板。工作区中的说明可能早于当前程序；在设置的数据交换区域检查并更新 AI 接口规范，程序会保留修改过的原文件。新建的调研任务携带创建时的程序内置规范；已登记的任务保留其原始上下文。原任务回写必须匹配工作区、任务授权、对象修订和正文基线；跨工作区纯新增时由用户选择合法挂载位置。

# ResearchAtlas 工作区操作说明

使用 ResearchAtlas GUI 或 research-cli 读取和维护工作区。运行 research-cli --help 获取命令，读写时通过 --workspace 显式选择此目录。批量修改前校验并预览，核对对象 ID、修订号与正文散列后再提交。导入外部调研结果时保留未核验状态。

content 和 prompts 目录中已登记的 Markdown 正文可使用文本编辑器。通过命令行接口读写结构化记录和附件。workspace.json、data、assets、history 和 .workspace 由应用维护。

复制给外部 AI 前请查看导出范围。个人笔记和大型附件默认排除。有关数据交换和调研任务格式，请查看 specifications 目录。

# ResearchAtlas

ResearchAtlas 是个人科研选题库。工作区用多级分类组织选题方向和具体选题，保存 Markdown 调研、文献证据、附件和评估。桌面端使用 Tauri 和 React，GUI 和独立 CLI 共用 Rust 业务核心。

项目按 docs/v0.1.4 中的设计基线开发。应用版本、工作区数据版本和交换包版本分别管理。当前应用版本为 0.1.0，工作区 schema 为 1，交换包版本为 1.0。

Windows x64 安装版和便携版可从 [GitHub Releases](https://github.com/xwbperson/ResearchAtlas/releases/latest) 下载。

## Windows 构建

需要支持 x64 MSVC 的 Rust 工具链、MSVC 构建工具、Node.js 和 Microsoft Edge WebView2。构建安装包时，Tauri 会获取 NSIS 和 WebView2 离线运行库（本机缓存已存在时可以复用部分依赖）。

本地已有调试构建时，直接运行 `target/debug/research-atlas.exe`。更新依赖后，可在项目根目录执行以下命令生成桌面程序和 CLI：

```powershell
cargo build --locked -p research-cli
Set-Location -LiteralPath '.\apps\desktop'
npm.cmd run tauri -- build --debug --no-bundle -- --locked
```

需要制作 Windows x64 安装包和便携包时，在项目根目录执行：

```powershell
Set-Location -LiteralPath '.\apps\desktop'
npm.cmd ci
Set-Location -LiteralPath '..\..'
.\scripts\build-windows.ps1
```

两种包和 `SHA256SUMS.txt` 均输出到 `target/x86_64-pc-windows-msvc/release/bundle/nsis`，也可在 GitHub Actions 手动运行 **Windows packages** 构建。

- 安装版运行 `ResearchAtlas_0.1.0_x64-setup.exe`。安装包包含 WebView2 离线运行库。
- 便携版解压 `ResearchAtlas_0.1.0_x64-portable.zip` 到可写目录，双击 `launch-portable.cmd`。它使用系统已有的 WebView2，并将程序配置保存在解压目录的 `portable-data` 下。科研工作区位置在应用中选择。

两种包均包含可独立使用的 `research-cli.exe`。

安装、示例工作区、调研任务、导入、备份和修复的操作步骤见 [Windows 用户手册](docs/用户手册.md)。

## 验证

```powershell
cargo test --locked --workspace
cargo fmt --all --check
Set-Location -LiteralPath '.\apps\desktop'
npm.cmd run typecheck
```

Windows 安装复测在项目根目录用 PowerShell 7 运行 `.\scripts\test-windows-install.ps1`。使用当前源码生成的安装包，桌面端在临时配置下打开合成工作区。可加上 `-CataloguePackage` 和真实目录 ZIP 的路径，用同一安装版 CLI 复测 2701 条目录记录。逐项结果与剩余条件见 [Windows 验收记录](docs/Windows验收记录.md)。当前本地运行版、实现调整和发布条件见 [交付与实现记录](docs/交付与实现记录.md)。

可用已有调试版 CLI 在临时工作区验收纯目录 ZIP。脚本会核对全包导入、只导入选中分支、重复导入、父子关系和正文文件数。将参数替换为实际 ZIP 路径。 [目录包验收说明](docs/Windows验收记录.md#实际目录-zip-复测)

```powershell
.\scripts\test-catalogue-zip.ps1 -Package 'D:\data\ResearchAtlas_v1.2.zip' -ExpectedRoots 7 -ExpectedBranches 374 -ExpectedDirections 2327
```

从程序首页创建或打开本地工作区。通用导入接受 JSON、ZIP 或目录包，可选择方向和挂载位置。方向页的“导入具体选题”将新增选题及其资料挂到当前方向。CLI 复用同一预览和提交逻辑。Markdown 正文可以在软件或外部编辑器中编辑。工作区的 AGENTS.md 和 specifications 目录提供外部调研接口、机器可读 Schema 和合成数据样例。

param([string]$Installer)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
if (-not $Installer) {
    $Installer = Join-Path $project 'target\x86_64-pc-windows-msvc\release\bundle\nsis\ResearchAtlas_0.1.0_x64-setup.exe'
}
$Installer = (Resolve-Path -LiteralPath $Installer).Path
$uninstallKeys = @('HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall')
$existing = Get-ChildItem -LiteralPath $uninstallKeys |
    ForEach-Object { Get-ItemProperty -LiteralPath $_.PSPath } |
    Where-Object DisplayName -eq 'ResearchAtlas'
if ($existing) { throw '本机已有当前用户安装。请在独立 Windows 测试环境运行此脚本。' }

$root = [IO.Directory]::CreateTempSubdirectory('researchatlas-install-test-').FullName
$application = Join-Path $root 'application'
$workspace = Join-Path $root '科研验收 工作区'
$fixture = Join-Path $project 'docs\v0.1.4\examples\方向快照往返示例'
$gui = Join-Path $application 'research-atlas.exe'
$cli = Join-Path $application 'research-cli.exe'
$uninstaller = Join-Path $application 'uninstall.exe'
$desktopProcess = $null

function Invoke-ResearchCli([string[]]$Command, [object]$InputData, [string]$ExpectedError) {
    if ($null -eq $InputData) {
        $stdout = & $cli --workspace $workspace --json @Command
    } else {
        $json = ConvertTo-Json $InputData -Depth 30 -Compress
        $stdout = $json | & $cli --workspace $workspace --json @Command --input -
    }
    $code = $LASTEXITCODE
    $result = ConvertFrom-Json -InputObject ($stdout -join "`n")
    if ($ExpectedError) {
        if ($code -eq 0 -or $result.error.code -ne $ExpectedError) { throw ($result | ConvertTo-Json -Depth 20 -Compress) }
    } elseif ($code -ne 0 -or -not $result.ok) {
        throw ($result | ConvertTo-Json -Depth 20 -Compress)
    }
    return $result
}

$previousEncoding = $OutputEncoding
$previousWebView = $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
$previousWebViewProfile = $env:WEBVIEW2_USER_DATA_FOLDER
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)

try {
    $setup = Start-Process -FilePath $Installer -ArgumentList '/S', "/D=$application" -WindowStyle Hidden -Wait -PassThru
    if ($setup.ExitCode -ne 0 -or !(Test-Path -LiteralPath $gui) -or !(Test-Path -LiteralPath $cli)) {
        throw '安装后找不到桌面程序或 CLI。'
    }
    $created = Invoke-ResearchCli @('workspace','create','--name','Windows 安装验收')
    $lockPath = Join-Path $workspace '.workspace\locks\write.lock'
    $lock = [IO.File]::Open($lockPath, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::ReadWrite)
    try {
        $lock.Lock(0,1)
        $null = Invoke-ResearchCli @('workspace','info') $null 'WORKSPACE_LOCKED'
    } finally { $lock.Dispose() }
    $options = @{path=$fixture; adopt_content_template=$true; adopt_current_evaluation=$true}
    $preview = Invoke-ResearchCli @('import','preview') $options
    $options.plan = $preview.data.plan
    $imported = Invoke-ResearchCli @('import','apply') $options
    if (!$imported.data.changed) { throw '样例未写入工作区。' }
    $directions = Invoke-ResearchCli @('category','tree')
    $direction = $directions.data | Where-Object {$_.record.fields.role -eq 'direction'} | Select-Object -First 1
    $evaluation = Invoke-ResearchCli @('evaluation','score','--id',$direction.record.fields.current_evaluation_id)
    if ($evaluation.data.score -ne 6) { throw '恢复后的评分与样例不符。' }
    $found = Invoke-ResearchCli @('search','query') @{query='前沿'}
    if (!$found.data.items) { throw '中文搜索无结果。' }
    $report = Join-Path $root '科研报告.md'
    $exported = Invoke-ResearchCli @('export','markdown') @{path=$report;scope=@{roots=@($direction.record.id)}}
    if (!(Test-Path -LiteralPath $report) -or $exported.data.attachment_files -ne 1) { throw '报告或随行附件未生成。' }
    $htmlReport = Join-Path $root '科研报告.html'
    $html = Invoke-ResearchCli @('export','html') @{path=$htmlReport;scope=@{roots=@($direction.record.id)}}
    $htmlText = Get-Content -LiteralPath $htmlReport -Encoding UTF8 -Raw
    $htmlAssets = @(Get-ChildItem -LiteralPath $html.data.attachment_directory -File)
    $sourceAsset = Join-Path $fixture 'assets\example.txt'
    if ($html.data.format -ne 'html' -or !$htmlText.Contains('报告目录') -or !$htmlText.Contains('当前评分 6.00 / 10') -or
        $htmlAssets.Count -ne 1 -or (Get-FileHash -LiteralPath $htmlReport).Hash -ne $html.data.sha256 -or
        (Get-FileHash -LiteralPath $htmlAssets[0].FullName).Hash -ne (Get-FileHash -LiteralPath $sourceAsset).Hash) {
        throw '离线 HTML 报告或随行附件校验失败。'
    }
    $citationInput = Join-Path $root '合成验收文献.ris'
    Set-Content -LiteralPath $citationInput -Encoding utf8NoBOM -Value @(
        'TY  - JOUR', 'TI  - 合成验收文献', 'AU  - 张三', 'PY  - 991', 'DO  - 10.1234/researchatlas-smoke', 'ER  - '
    )
    $citationPreview = Invoke-ResearchCli @('reference','bibliography-preview') @{path=$citationInput}
    $citation = Invoke-ResearchCli @('reference','bibliography-import') @{path=$citationInput;plan=$citationPreview.data.plan}
    $createdReference = $citation.data.data.report.records[0]
    if ($createdReference.action -ne 'create') { throw '安装版未写入合成文献。' }
    $citationRecord = Invoke-ResearchCli @('reference','get','--id',$createdReference.target.id)
    if ($citationRecord.data.fields.year -ne 991) { throw '安装版未保留文献年份。' }
    foreach ($extension in @('bib', 'ris')) {
        $citationOutput = Join-Path $root "往返文献.$extension"
        $savedCitation = Invoke-ResearchCli @('reference','bibliography-export') @{
            path=$citationOutput;ids=@($createdReference.target.id)
        }
        $citationCheck = Invoke-ResearchCli @('reference','bibliography-preview') @{path=$citationOutput}
        if ($savedCitation.data.records -ne 1 -or $citationCheck.data.references[0].title -ne '合成验收文献' -or
            $citationCheck.data.report.records[0].action -ne 'reuse') {
            throw '安装版文献往返校验失败。'
        }
    }

    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--proxy-server=http://127.0.0.1:9 --disable-quic'
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $root 'webview-test-profile'
    $desktopProcess = Start-Process -FilePath $gui -WorkingDirectory $root -WindowStyle Hidden -PassThru
    $webview = $null
    for ($attempt = 0; $attempt -lt 30 -and !$webview; $attempt++) {
        if ($desktopProcess.HasExited) { throw '桌面程序在初始化期间退出。' }
        $webview = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($desktopProcess.Id) AND Name='msedgewebview2.exe'"
        if (!$webview) { Start-Sleep -Milliseconds 500 }
    }
    if (!$webview) { throw '未检测到安装版桌面程序的 WebView2。' }
    if (!$webview.CommandLine.Contains('--proxy-server=http://127.0.0.1:9')) { throw '测试 WebView2 未使用指定代理。' }

    $hashBefore = (Get-FileHash -LiteralPath (Join-Path $workspace 'workspace.json')).Hash
    $dbBefore = (Get-FileHash -LiteralPath (Join-Path $workspace 'data\workspace.sqlite')).Hash
} finally {
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $previousWebView
    $env:WEBVIEW2_USER_DATA_FOLDER = $previousWebViewProfile
    $OutputEncoding = $previousEncoding
    if ($desktopProcess -and !$desktopProcess.HasExited) {
        if (!$desktopProcess.CloseMainWindow() -or !$desktopProcess.WaitForExit(3000)) {
            Stop-Process -InputObject $desktopProcess
            $desktopProcess.WaitForExit()
        }
    }
    if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
        $result = Start-Process -FilePath $uninstaller -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
        if ($result.ExitCode -ne 0 -or (Test-Path -LiteralPath $gui) -or (Test-Path -LiteralPath $cli)) { throw '验收安装未正确卸载。' }
    }
}

if ((Get-FileHash -LiteralPath (Join-Path $workspace 'workspace.json')).Hash -ne $hashBefore -or
    (Get-FileHash -LiteralPath (Join-Path $workspace 'data\workspace.sqlite')).Hash -ne $dbBefore) {
    throw '卸载前后的工作区清单或 SQLite 散列发生变化。'
}
$builtCli = Join-Path (Split-Path -Parent $Installer) '..\..\research-cli.exe'
if (Test-Path -LiteralPath $builtCli -PathType Leaf) {
    $cli = (Resolve-Path -LiteralPath $builtCli).Path
    $reopened = Invoke-ResearchCli @('workspace','info')
    if ($reopened.workspace_id -ne $created.workspace_id) { throw '卸载后无法读取原工作区身份。' }
}
[pscustomobject]@{
    InstallerBytes = (Get-Item -LiteralPath $Installer).Length
    InstallerSha256 = (Get-FileHash -LiteralPath $Installer).Hash
    Workspace = $workspace
    WorkspaceId = $created.workspace_id
    VerifiedScore = $evaluation.data.score
    HtmlReportVerified = $true
    BibliographyVerified = $true
    WebView2Started = $true
    CrossProcessLockVerified = $true
    UninstallPreservedWorkspace = $true
} | ConvertTo-Json -Compress

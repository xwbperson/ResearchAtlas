param(
    [Parameter(Mandatory)]
    [string]$InputPath,
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$inputFile = Get-Item -LiteralPath $InputPath
if ($inputFile.PSIsContainer) { throw '请选择 AI 返回的 JSON 文件。' }
$result = Get-Content -LiteralPath $inputFile.FullName -Raw -Encoding utf8 |
    ConvertFrom-Json -AsHashtable -Depth 64
$manifest = $result.manifest
$records = $result.records
$markdown = $result.markdown
if ($manifest -isnot [System.Collections.IDictionary] -or
    $records -isnot [array] -or $records.Count -eq 0 -or
    $markdown -isnot [System.Collections.IDictionary]) {
    throw 'JSON 顶层须提供 manifest 对象、非空 records 数组和 markdown 对象。'
}
if ($manifest.format -cne 'research-topic-package' -or $manifest.schema_version -cne '1.0' -or
    $manifest.package_type -cne 'direction' -or $manifest.records_file -cne 'records.json' -or
    $manifest.source.task_id -or $manifest.source_workspace_id -or $manifest.Contains('files')) {
    throw '请使用模板中的独立方向包清单。'
}

$declared = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($record in $records) {
    if ($record -isnot [System.Collections.IDictionary] -or $record.op -cne 'create' -or
        $record.fields -isnot [System.Collections.IDictionary]) {
        throw '所有 records 条目须为 create 并包含 fields 对象。'
    }
    if ($record.fields.Contains('body_file')) {
        $bodyPath = $record.fields.body_file
        if ($bodyPath -isnot [string] -or $bodyPath -cnotmatch '\Acontent/[a-z0-9_-]+\.md\z') {
            throw "正文路径须形如 content/overview.md。收到 $bodyPath"
        }
        $null = $declared.Add($bodyPath)
    }
}
if (-not $declared.SetEquals([string[]]@($markdown.Keys))) {
    throw 'markdown 的文件名必须与 records 中引用的正文路径一一对应。'
}
foreach ($name in $declared) {
    if ($markdown[$name] -isnot [string]) { throw "Markdown 正文必须为字符串。收到 $name" }
}

if (!$OutputDirectory) {
    $OutputDirectory = Join-Path $inputFile.DirectoryName "$($inputFile.BaseName)-导入包"
}
$destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $destination) { throw "导入包目录已经存在。请选择新目录。 $destination" }
$parent = Split-Path -Parent $destination
if (!(Test-Path -LiteralPath $parent -PathType Container)) { throw "请先选择已有的上级目录。 $parent" }

# New-Item fails if a different process creates the destination after the check.
$null = New-Item -ItemType Directory -Path $destination
$manifest | ConvertTo-Json -Depth 64 | Set-Content -LiteralPath (Join-Path $destination 'manifest.json') -Encoding utf8NoBOM
@{ records = $records } | ConvertTo-Json -Depth 64 |
    Set-Content -LiteralPath (Join-Path $destination 'records.json') -Encoding utf8NoBOM
if ($declared.Count) {
    $null = New-Item -ItemType Directory -Path (Join-Path $destination 'content')
    foreach ($name in $declared) {
        [IO.File]::WriteAllText((Join-Path $destination $name), $markdown[$name])
    }
}
$destination

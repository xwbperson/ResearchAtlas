#Requires -Version 7.0
param(
    [Parameter(Mandatory)] [string]$Package,
    [string]$Cli = (Join-Path $PSScriptRoot '../target/debug/research-cli.exe'),
    [int]$ExpectedRoots,
    [int]$ExpectedBranches,
    [int]$ExpectedDirections
)

$ErrorActionPreference = 'Stop'
$Package = (Resolve-Path -LiteralPath $Package).Path
$Cli = (Resolve-Path -LiteralPath $Cli).Path
$expected = @{}
foreach ($parameter in @('ExpectedRoots', 'ExpectedBranches', 'ExpectedDirections')) {
    if ($PSBoundParameters.ContainsKey($parameter)) { $expected[$parameter] = $PSBoundParameters[$parameter] }
}

function Invoke-ResearchCli([string[]]$Command, [object]$Payload = $null) {
    if ($null -eq $Payload) {
        $stdout = & $Cli --workspace $workspace --json @Command
    } else {
        $json = ConvertTo-Json -InputObject $Payload -Depth 30 -Compress
        $stdout = $json | & $Cli --workspace $workspace --json @Command --input -
    }
    $exitCode = $LASTEXITCODE
    $response = ConvertFrom-Json -InputObject ($stdout -join "`n")
    if ($exitCode -ne 0 -or -not $response.ok) {
        throw "CLI $($Command -join ' ') 失败（退出码 $exitCode）：$($response.error.code) $($response.error.message)"
    }
    $response
}

function Read-ZipJson($Archive, [string]$Name) {
    $entry = $Archive.GetEntry($Name)
    if ($null -eq $entry) { throw "缺少根目录文件 $Name" }
    $reader = [IO.StreamReader]::new($entry.Open(), [Text.Encoding]::UTF8)
    try { ConvertFrom-Json -InputObject ($reader.ReadToEnd()) }
    finally { $reader.Dispose() }
}

function Assert-Creates($Rows, $SourceRecords) {
    if ($Rows.Count -ne $SourceRecords.Count) { throw '导入报告记录数与源目录不同。' }
    $ids = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    $uniqueTargets = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($row in $Rows) {
        $key = [string]$row.record_key
        $id = [string]$row.target.id
        if ($row.kind -cne 'category' -or $row.action -cne 'create' -or !$SourceRecords.ContainsKey($key) -or
            !$id -or !$ids.TryAdd($key, $id) -or !$uniqueTargets.Add($id)) {
            throw "目录记录 $key 的新增结果或目标 ID 不一致。"
        }
    }
    return ,$ids
}

$tempParent = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path
$root = Join-Path $tempParent ('researchatlas-catalogue-test-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $root
$workspace = Join-Path $root '目录包验收 工作区'
$previousEncoding = $OutputEncoding
$previousConsoleEncoding = [Console]::OutputEncoding

try {
    $OutputEncoding = [Text.UTF8Encoding]::new($false)
    [Console]::OutputEncoding = $OutputEncoding
    $sourceHash = (Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash
    $created = (Invoke-ResearchCli @('workspace', 'create', '--name', '目录包验收')).data
    $inspection = (Invoke-ResearchCli @('import', 'inspect') @{ path = $Package }).data
    if (!$inspection.fingerprint) { throw '无法确认数据包指纹。' }

    $archive = [IO.Compression.ZipFile]::OpenRead($Package)
    try {
        $manifest = Read-ZipJson $archive 'manifest.json'
        $document = Read-ZipJson $archive 'records.json'
    } finally { $archive.Dispose() }
    $sourceRecords = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $roots = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($entry in $manifest.roots) {
        if (!$entry.local -or !$roots.Add([string]$entry.local)) { throw '清单应以唯一的包内键声明根节点。' }
    }
    foreach ($row in $document.records) {
        if ($row.kind -cne 'category' -or $row.op -cne 'create' -or $row.fields.role -cnotin @('branch', 'direction') -or
            !$row.record_key -or !$sourceRecords.TryAdd([string]$row.record_key, $row)) {
            throw '此脚本仅验收由普通分类和选题方向组成的纯新增目录包。'
        }
    }
    if (!$sourceRecords.Count -or !$roots.Count) { throw '源目录缺少记录或根节点。' }
    foreach ($key in $roots) {
        if (!$sourceRecords.ContainsKey($key)) { throw "缺少清单指定的根节点 $key。" }
    }
    $branches = 0
    foreach ($row in $sourceRecords.Values) {
        if ($row.fields.role -ceq 'branch') { $branches++ }
        $parent = [string]$row.fields.parent.local
        if ($roots.Contains($row.record_key)) {
            if ($row.fields.parent) { throw "根节点 $($row.record_key) 不应包含父级。" }
        } elseif (!$sourceRecords.ContainsKey($parent) -or $sourceRecords[$parent].fields.role -cne 'branch') {
            throw "记录 $($row.record_key) 缺少合法的包内普通分类父级。"
        }
    }
    $directions = $sourceRecords.Count - $branches
    $counts = @{ExpectedRoots = $roots.Count; ExpectedBranches = $branches; ExpectedDirections = $directions}
    foreach ($parameter in $expected.Keys) {
        if ($counts[$parameter] -ne $expected[$parameter]) {
            throw "预期 $parameter 为 $($expected[$parameter])，源 ZIP 实际为 $($counts[$parameter])。"
        }
    }

    $options = @{path = $Package; mount_at_root = $true; expected_package_fingerprint = $inspection.fingerprint}
    $database = Join-Path $workspace 'data/workspace.sqlite'
    $baseline = (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $preview = Invoke-ResearchCli @('import', 'preview') $options
    $previewSeconds = $timer.Elapsed.TotalSeconds
    $previewIds = Assert-Creates $preview.data.report.records $sourceRecords
    if ($preview.workspace_revision -ne $created.workspace_revision -or
        (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash -ne $baseline) {
        throw '预览改变了目标工作区修订或数据库内容。'
    }

    $options.plan = $preview.data.plan
    $timer.Restart()
    $result = (Invoke-ResearchCli @('import', 'apply') $options).data
    $applySeconds = $timer.Elapsed.TotalSeconds
    if (!$result.changed) { throw '导入未提交新增目录。' }
    $ids = Assert-Creates $result.data.report.records $sourceRecords
    $tree = (Invoke-ResearchCli @('category', 'tree')).data
    if ($tree.Count -ne $sourceRecords.Count) { throw '分类树的节点总数不一致。' }
    $treeById = @{}
    foreach ($node in $tree) { $treeById[[string]$node.record.id] = $node }
    foreach ($row in $sourceRecords.Values) {
        $key = [string]$row.record_key
        $id = $ids[$key]
        $node = $treeById[$id]
        $parentKey = [string]$row.fields.parent.local
        $parentId = if ($parentKey) { $ids[$parentKey] }
        $depth = if ($parentKey) { $treeById[$parentId].depth + 1 } else { 0 }
        if ($id -cne $previewIds[$key] -or !$node -or $node.record.kind -cne 'category' -or
            $node.record.fields.role -cne $row.fields.role -or $node.record.fields.title -cne ([string]$row.fields.title).Trim() -or
            $node.record.scope_id -ne $parentId -or $node.depth -ne $depth) {
            throw "导入后目录节点 $key 的身份、名称、角色或父子关系不一致。"
        }
    }
    $info = (Invoke-ResearchCli @('workspace', 'info')).data
    $sections = (Invoke-ResearchCli @('section', 'list', '--limit', '1')).data.items
    $content = @(Get-ChildItem -LiteralPath (Join-Path $workspace 'content') -Recurse -File -Force)
    if ($info.category_count -ne $sourceRecords.Count -or $info.topic_count -ne 0 -or
        $info.reference_count -ne 0 -or $sections.Count -gt 0 -or $content.Count -gt 0) {
        throw '导入后存在额外记录、调研板块或正文文件。'
    }
    $doctor = (Invoke-ResearchCli @('workspace', 'doctor')).data
    if (!$doctor.healthy) { throw '目录导入后工作区完整性检查未通过。' }
    if ((Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash -ne $sourceHash) { throw '源 ZIP 在验收期间发生变化。' }

    [ordered]@{
        result = 'passed'; package_sha256 = $sourceHash; operation_id = $result.operation_id
        roots = $roots.Count; branches = $branches; directions = $directions
        maximum_depth = ($tree | Measure-Object -Property depth -Maximum).Maximum
        topics = $info.topic_count; sections = $sections.Count; content_files = $content.Count
        preview_seconds = [Math]::Round($previewSeconds, 3); apply_seconds = [Math]::Round($applySeconds, 3)
    } | ConvertTo-Json -Compress
} finally {
    $OutputEncoding = $previousEncoding
    [Console]::OutputEncoding = $previousConsoleEncoding
    $resolved = (Resolve-Path -LiteralPath $root).Path
    if ($resolved -cne $root -or (Split-Path -Parent $resolved) -ine $tempParent -or
        (Split-Path -Leaf $resolved) -cnotlike 'researchatlas-catalogue-test-*' -or
        ((Get-Item -LiteralPath $resolved -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "临时目录路径已变化，请人工核对：$resolved"
    }
    Remove-Item -LiteralPath $resolved -Force -Recurse
}

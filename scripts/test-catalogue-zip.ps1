#Requires -Version 7.0
param(
    [Parameter(Mandatory)] [string]$Package,
    [string]$Cli = (Join-Path $PSScriptRoot '../target/debug/research-cli.exe'),
    [int]$ExpectedRoots,
    [int]$ExpectedBranches,
    [int]$ExpectedDirections
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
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

function Assert-Mappings($Rows, $SourceRecords, [string]$Action) {
    if ($Rows.Count -ne $SourceRecords.Count) { throw '导入报告记录数与源目录不同。' }
    $ids = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
    $uniqueTargets = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($row in $Rows) {
        $key = [string]$row.record_key
        $id = [string]$row.target.id
        if ($row.kind -cne 'category' -or $row.action -cne $Action -or !$SourceRecords.ContainsKey($key) -or
            !$id -or !$ids.TryAdd($key, $id) -or !$uniqueTargets.Add($id)) {
            throw "目录记录 $key 的动作应为 $Action，且应具有唯一的目标 ID。"
        }
    }
    return ,$ids
}

function Invoke-CatalogueScenario($SourceRecords, [hashtable]$Options, [string]$MountParent) {
    $database = Join-Path $workspace 'data/workspace.sqlite'
    $original = (Invoke-ResearchCli @('workspace', 'info')).data
    $baseline = (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $preview = Invoke-ResearchCli @('import', 'preview') $Options
    $previewSeconds = $timer.Elapsed.TotalSeconds
    $previewIds = Assert-Mappings $preview.data.report.records $SourceRecords 'create'
    $expectedRootCount = @($SourceRecords.Values | Where-Object { !$_.fields.parent }).Count
    if ($preview.data.report.root_count -ne $expectedRootCount -or
        $preview.data.package_fingerprint -cne $Options.expected_package_fingerprint) {
        throw '预览中的根节点数或数据包指纹与已检查的范围不一致。'
    }
    if ($preview.workspace_revision -ne $original.workspace_revision -or
        (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash -ne $baseline) {
        throw '预览改变了目标工作区修订或数据库内容。'
    }

    $applyOptions = $Options.Clone()
    $applyOptions.plan = $preview.data.plan
    $timer.Restart()
    $result = (Invoke-ResearchCli @('import', 'apply') $applyOptions).data
    $applySeconds = $timer.Elapsed.TotalSeconds
    if (!$result.changed) { throw '导入未提交新增目录。' }
    if ($result.data.package_id -ne $preview.data.package_id -or
        $result.data.report.root_count -ne $expectedRootCount -or
        $result.workspace_revision -ne ($original.workspace_revision + 1)) {
        throw '提交结果的包身份、根节点数或工作区修订不符合预览。'
    }
    $ids = Assert-Mappings $result.data.report.records $SourceRecords 'create'
    $tree = (Invoke-ResearchCli @('category', 'tree')).data
    $expectedNodes = $original.category_count + $SourceRecords.Count
    if ($tree.Count -ne $expectedNodes) { throw '分类树的节点总数不一致。' }
    $treeById = @{}
    foreach ($node in $tree) { $treeById[[string]$node.record.id] = $node }
    if ($MountParent) {
        $mount = $treeById[$MountParent]
        if (!$mount -or $mount.depth -ne 0 -or $mount.record.scope_id -or $mount.record.fields.role -cne 'branch' -or
            $mount.record.fields.title -cne '目录包挂载点') {
            throw '目标分类在导入后不可用或被改动。'
        }
    }
    foreach ($row in $SourceRecords.Values) {
        $key = [string]$row.record_key
        $id = $ids[$key]
        $node = $treeById[$id]
        $parentKey = [string]$row.fields.parent.local
        $parentId = if ($parentKey) { $ids[$parentKey] } elseif ($MountParent) { $MountParent }
        $depth = if ($parentId) { $treeById[$parentId].depth + 1 } else { 0 }
        if ($id -cne $previewIds[$key] -or !$node -or $node.record.kind -cne 'category' -or
            $node.record.fields.role -cne $row.fields.role -or $node.record.fields.title -cne ([string]$row.fields.title).Trim() -or
            $node.record.scope_id -ne $parentId -or $node.depth -ne $depth) {
            throw "导入后目录节点 $key 的身份、名称、角色或父子关系不一致。"
        }
    }

    $info = (Invoke-ResearchCli @('workspace', 'info')).data
    $replayPreview = (Invoke-ResearchCli @('import', 'preview') $Options).data
    $replayIds = Assert-Mappings $replayPreview.report.records $SourceRecords 'already_applied'
    foreach ($key in $ids.Keys) {
        if ($replayIds[$key] -cne $ids[$key]) { throw "重复导入时改变了记录 $key 的映射。" }
    }
    $applyOptions.plan = $replayPreview.plan
    $replay = Invoke-ResearchCli @('import', 'apply') $applyOptions
    if ($replay.data.changed -or $replay.workspace_revision -ne $info.workspace_revision) {
        throw '重复导入改变了工作区修订或数据。'
    }

    $info = (Invoke-ResearchCli @('workspace', 'info')).data
    $sections = (Invoke-ResearchCli @('section', 'list', '--limit', '1')).data.items
    $content = @(Get-ChildItem -LiteralPath (Join-Path $workspace 'content') -Recurse -File -Force)
    if ($info.category_count -ne $expectedNodes -or $info.topic_count -ne 0 -or
        $info.reference_count -ne 0 -or $sections.Count -gt 0 -or $content.Count -gt 0) {
        throw '导入后存在额外记录、调研板块或正文文件。'
    }
    $doctor = (Invoke-ResearchCli @('workspace', 'doctor')).data
    if (!$doctor.healthy) { throw '目录导入后工作区完整性检查未通过。' }

    [ordered]@{
        operation_id = $result.operation_id; nodes_created = $SourceRecords.Count
        maximum_depth = ($tree | Measure-Object -Property depth -Maximum).Maximum
        topics = $info.topic_count; sections = $sections.Count; content_files = $content.Count
        preview_seconds = [Math]::Round($previewSeconds, 3); apply_seconds = [Math]::Round($applySeconds, 3)
        replay_preserved_revision = $true
    }
}

$tempParent = [IO.Path]::TrimEndingDirectorySeparator((Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path)
$root = Join-Path $tempParent ('researchatlas-catalogue-test-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $root
$workspace = Join-Path $root '目录包验收 工作区'
$previousEncoding = $OutputEncoding
$previousConsoleEncoding = [Console]::OutputEncoding

try {
    $OutputEncoding = [Text.UTF8Encoding]::new($false)
    [Console]::OutputEncoding = $OutputEncoding
    $sourceHash = (Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash
    $null = Invoke-ResearchCli @('workspace', 'create', '--name', '目录包验收')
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
    $children = [Collections.Generic.Dictionary[string, Collections.Generic.List[string]]]::new([StringComparer]::Ordinal)
    foreach ($row in $sourceRecords.Values) {
        if ($row.fields.role -ceq 'branch') { $branches++ }
        $parent = [string]$row.fields.parent.local
        if ($roots.Contains($row.record_key)) {
            if ($row.fields.parent) { throw "根节点 $($row.record_key) 不应包含父级。" }
        } elseif (!$sourceRecords.ContainsKey($parent) -or $sourceRecords[$parent].fields.role -cne 'branch') {
            throw "记录 $($row.record_key) 缺少合法的包内普通分类父级。"
        } else {
            if (!$children.ContainsKey($parent)) { $children[$parent] = [Collections.Generic.List[string]]::new() }
            $children[$parent].Add([string]$row.record_key)
        }
    }
    $directions = $sourceRecords.Count - $branches
    $counts = @{ExpectedRoots = $roots.Count; ExpectedBranches = $branches; ExpectedDirections = $directions}
    foreach ($parameter in $expected.Keys) {
        if ($counts[$parameter] -ne $expected[$parameter]) {
            throw "预期 $parameter 为 $($expected[$parameter])，源 ZIP 实际为 $($counts[$parameter])。"
        }
    }

    $baseOptions = @{path = $Package; expected_package_fingerprint = $inspection.fingerprint}
    $fullOptions = $baseOptions + @{mount_at_root = $true}
    $full = Invoke-CatalogueScenario $sourceRecords $fullOptions

    $selectedRoot = [string]$manifest.roots[0].local
    $selectedRecords = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $queue = [Collections.Generic.Queue[string]]::new()
    $queue.Enqueue($selectedRoot)
    while ($queue.Count) {
        $key = $queue.Dequeue()
        if (!$selectedRecords.TryAdd($key, $sourceRecords[$key])) {
            throw "选中分支存在重复节点 $key。"
        }
        if ($children.ContainsKey($key)) {
            foreach ($child in $children[$key]) { $queue.Enqueue($child) }
        }
    }

    $workspace = Join-Path $root '选择单个根分类验收 工作区'
    $null = Invoke-ResearchCli @('workspace', 'create', '--name', '选区验收')
    $mountId = [guid]::NewGuid().ToString()
    $null = Invoke-ResearchCli @('category', 'create', '--id', $mountId, '--role', 'branch', '--title', '目录包挂载点')
    $partialOptions = $baseOptions + @{target_parent_id = $mountId; selected_roots = @($selectedRoot)}
    $partial = Invoke-CatalogueScenario $selectedRecords $partialOptions $mountId
    if ((Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash -ne $sourceHash) { throw '源 ZIP 在验收期间发生变化。' }

    $summary = [ordered]@{
        result = 'passed'; package_sha256 = $sourceHash
        roots = $roots.Count; branches = $branches; directions = $directions
    }
    foreach ($key in $full.Keys) { $summary[$key] = $full[$key] }
    $summary['selected_root'] = $selectedRoot
    $summary['selected_import'] = $partial
    $summary | ConvertTo-Json -Depth 5 -Compress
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

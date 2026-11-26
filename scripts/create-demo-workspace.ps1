param(
    [string]$Workspace = 'target/示例科研工作区',
    [string]$Cli = 'target/x86_64-pc-windows-msvc/release/research-cli.exe'
)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$workspacePath = [IO.Path]::GetFullPath($Workspace, $project)
$updatePath = "$workspacePath-增量包"
$cliPath = (Resolve-Path -LiteralPath ([IO.Path]::GetFullPath($Cli, $project))).Path
if (Test-Path -LiteralPath $workspacePath) { throw "请选择尚未存在的示例工作区目录。当前路径为 $workspacePath" }
if (Test-Path -LiteralPath $updatePath) { throw "请选择尚未存在的增量包目录。当前路径为 $updatePath" }
$fixture = Join-Path $project 'docs/v0.1.4/examples/方向快照往返示例'

function Invoke-DemoCli([string[]]$Command, [object]$InputData) {
    if ($null -eq $InputData) {
        $stdout = & $cliPath --workspace $workspacePath --json @Command
    } else {
        $stdout = ConvertTo-Json -InputObject $InputData -Depth 16 -Compress |
            & $cliPath --workspace $workspacePath --json @Command --input -
    }
    $exitCode = $LASTEXITCODE
    $response = ConvertFrom-Json -InputObject ($stdout -join "`n")
    if ($exitCode -ne 0 -or !$response.ok) { throw ($stdout -join "`n") }
    if ($response.PSObject.Properties['data']) { return $response.data }
    return $response
}

$null = Invoke-DemoCli @('workspace','create','--name','ResearchAtlas 示例科研工作区')
$options = @{path=$fixture; adopt_content_template=$true; adopt_current_evaluation=$true}
$preview = Invoke-DemoCli @('import','preview') $options
$options.plan = $preview.plan
$null = Invoke-DemoCli @('import','apply') $options

$tree = Invoke-DemoCli @('category','tree')
$direction = $tree | Where-Object { $_.record.fields.role -eq 'direction' } | Select-Object -First 1
$topicId = [guid]::NewGuid().ToString()
$null = Invoke-DemoCli @('batch','apply') @{operations=@(@{
    action='create'; kind='topic'; id=$topicId; fields=@{
        direction_id=$direction.record.id; title='合成选题示例'; summary='试用调研板块、资料关联与评估流程。'
    }
})}
$info = Invoke-DemoCli @('workspace','info')
$diagnostic = Invoke-DemoCli @('workspace','doctor')
$score = Invoke-DemoCli @('evaluation','score','--id',$direction.record.fields.current_evaluation_id)
if (!$diagnostic.healthy -or $info.topic_count -lt 1 -or [math]::Abs($score.score - 6) -gt 0.000001) {
    throw '示例工作区未通过正文、选题及评分检查。'
}

$sections = Invoke-DemoCli @('section','list','--scope-id',$topicId)
$frontier = $sections.items | Where-Object { $_.fields.key -eq 'frontier' } | Select-Object -First 1
$manifest = @{
    format='research-topic-package'; schema_version='1.0'; package_id=[guid]::NewGuid().ToString()
    package_type='update'; title='合成前沿板块增量'; created_at=[DateTimeOffset]::UtcNow.ToString('o')
    source=@{kind='manual'}; source_workspace_id=$info.workspace_id; roots=@(@{local='frontier'})
    target_hint=$null; records_file='records.json'; omitted=@()
}
$records = @{records=@(@{
    record_key='frontier'; id=$frontier.id; kind='section'; op='update'; expect_revision=$frontier.revision
    expect_body_hash=$frontier.body_hash; fields=@{body_file='frontier.md'; content_status='draft'}
})}
$null = New-Item -ItemType Directory -Path $updatePath
Set-Content -LiteralPath (Join-Path $updatePath 'manifest.json') -Encoding utf8NoBOM -Value (ConvertTo-Json $manifest -Depth 10)
Set-Content -LiteralPath (Join-Path $updatePath 'records.json') -Encoding utf8NoBOM -Value (ConvertTo-Json $records -Depth 10)
Set-Content -LiteralPath (Join-Path $updatePath 'frontier.md') -Encoding utf8NoBOM -Value '这是供试用导入预览的合成前沿正文。'
$updatePreview = Invoke-DemoCli @('import','preview') @{path=$updatePath}
if (@($updatePreview.report.records).Count -ne 1 -or $updatePreview.report.records[0].action -ne 'update') {
    throw '最小增量包未通过预览。'
}

[pscustomobject]@{
    Workspace = $workspacePath
    UpdatePackage = $updatePath
    WorkspaceId = $info.workspace_id
    Directions = @($tree | Where-Object { $_.record.fields.role -eq 'direction' }).Count
    Topics = $info.topic_count
    References = $info.reference_count
    Score = $score.score
    Healthy = $diagnostic.healthy
}

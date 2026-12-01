#Requires -Version 7.0
param(
    [string]$Installer,
    [string]$CataloguePackage,
    [switch]$AllowRunnerWebViewProxy
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
if (-not $Installer) {
    $Installer = Join-Path $project 'target\x86_64-pc-windows-msvc\release\bundle\nsis\ResearchAtlas_0.1.0_x64-setup.exe'
}
$Installer = (Resolve-Path -LiteralPath $Installer).Path
if ($CataloguePackage) { $CataloguePackage = (Resolve-Path -LiteralPath $CataloguePackage).Path }
$installerBytes = (Get-Item -LiteralPath $Installer).Length
$installerSha256 = (Get-FileHash -LiteralPath $Installer -Algorithm SHA256).Hash
$uninstallKeys = @('HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall')
$existing = $uninstallKeys | Where-Object { Test-Path -LiteralPath $_ } |
    ForEach-Object { Get-ChildItem -LiteralPath $_ } |
    ForEach-Object { Get-ItemProperty -LiteralPath $_.PSPath } |
    Where-Object DisplayName -eq 'ResearchAtlas'
if ($existing) { throw '本机已有当前用户安装。请在独立 Windows 测试环境运行此脚本。' }

$root = Join-Path ([IO.Path]::GetTempPath()) ('researchatlas-install-test-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $root
$application = Join-Path $root 'application'
$workspace = Join-Path $root '科研验收 工作区'
$fixture = Join-Path $project 'docs\v0.1.4\examples\方向快照往返示例'
$gui = Join-Path $application 'research-atlas.exe'
$cli = Join-Path $application 'research-cli.exe'
$postUninstallCli = Join-Path $root 'research-cli.exe'
$applicationProfile = Join-Path $root 'application-test-profile'
$uninstaller = Join-Path $application 'uninstall.exe'
$desktopProcess = $null
$catalogueResult = $null

function Invoke-ResearchCli([string[]]$Command, [object]$InputData, [string]$ExpectedError, [string]$WorkspacePath = $workspace) {
    if ($null -eq $InputData) {
        $stdout = & $cli --workspace $WorkspacePath --json @Command
    } else {
        $json = ConvertTo-Json $InputData -Depth 30 -Compress
        $stdout = $json | & $cli --workspace $WorkspacePath --json @Command --input -
    }
    $code = $LASTEXITCODE
    $result = ConvertFrom-Json -InputObject ($stdout -join "`n")
    $failed = if ($ExpectedError) { $code -eq 0 -or $result.error.code -ne $ExpectedError }
        else { $code -ne 0 -or -not $result.ok }
    if ($failed) {
        throw "CLI $($Command -join ' ')：$($result | ConvertTo-Json -Depth 20 -Compress)"
    }
    return $result
}

function Test-InstalledSchemaRepair {
    if (!('ResearchAtlasAcceptance.SqliteFixture' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

namespace ResearchAtlasAcceptance {
    public static class SqliteFixture {
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int RowCallback(IntPtr state, int count, IntPtr values, IntPtr names);

        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        private static extern int sqlite3_open_v2([MarshalAs(UnmanagedType.LPUTF8Str)] string path,
            out IntPtr db, int flags, IntPtr vfs);
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        private static extern int sqlite3_exec(IntPtr db, [MarshalAs(UnmanagedType.LPUTF8Str)] string sql,
            RowCallback callback, IntPtr state, out IntPtr error);
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        private static extern int sqlite3_close(IntPtr db);
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        private static extern void sqlite3_free(IntPtr pointer);

        private static void Run(string path, string sql, bool write, RowCallback callback) {
            int code = sqlite3_open_v2(path, out var db, write ? 2 : 1, IntPtr.Zero);
            try {
                if (code != 0) throw new InvalidOperationException($"SQLite open failed ({code})");
                code = sqlite3_exec(db, sql, callback, IntPtr.Zero, out var error);
                try {
                    if (code != 0) throw new InvalidOperationException($"SQLite fixture query failed ({code}): {Marshal.PtrToStringUTF8(error)}");
                } finally {
                    if (error != IntPtr.Zero) sqlite3_free(error);
                }
            } finally {
                if (db != IntPtr.Zero) sqlite3_close(db);
            }
        }

        public static string[] ReadIdentity(string path) {
            string[] row = Array.Empty<string>();
            Run(path, "SELECT workspace_id, revision, " +
                "(SELECT count(*) FROM sqlite_master WHERE type='table' AND name='workspace_settings') " +
                "FROM workspace_meta WHERE singleton=1", false, (_, count, values, names) => {
                row = new string[count];
                for (int i = 0; i < count; i++) row[i] = Marshal.PtrToStringUTF8(Marshal.ReadIntPtr(values, i * IntPtr.Size));
                return 0;
            });
            return row;
        }

        public static void RemoveSettings(string path) {
            Run(path, "DROP TABLE workspace_settings", true, null);
        }
    }
}
'@
    }
    $schemaWorkspace = Join-Path $root '设置表修复验收'
    $database = Join-Path $schemaWorkspace 'data\workspace.sqlite'
    $created = Invoke-ResearchCli @('workspace','create','--name','设置表修复验收') -WorkspacePath $schemaWorkspace
    $existingCategory = [guid]::NewGuid().ToString()
    $null = Invoke-ResearchCli @('batch','apply') @{operations=@(
        @{action='create';kind='category';id=$existingCategory;fields=@{title='修复前已有的分类';role='branch'}}
    )} -WorkspacePath $schemaWorkspace
    $baseline = [ResearchAtlasAcceptance.SqliteFixture]::ReadIdentity($database)
    $options = @{path=$fixture;adopt_content_template=$true;adopt_current_evaluation=$true}
    if ($baseline.Count -ne 3 -or $baseline[0] -ne $created.workspace_id -or $baseline[2] -ne '1') {
        throw '安装版创建工作区时未登记工作区身份或设置表。'
    }
    $null = Invoke-ResearchCli @('import','preview') $options -WorkspacePath $schemaWorkspace
    [ResearchAtlasAcceptance.SqliteFixture]::RemoveSettings($database)
    $hashAfterFault = (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash
    $normalOpen = Invoke-ResearchCli @('import','preview') $options 'WORKSPACE_SCHEMA_INCOMPLETE' -WorkspacePath $schemaWorkspace
    $doctor = Invoke-ResearchCli @('workspace','doctor') -WorkspacePath $schemaWorkspace
    $issue = $doctor.data.issues | Where-Object code -eq 'WORKSPACE_SCHEMA_INCOMPLETE' | Select-Object -First 1
    if ($doctor.data.healthy -or !$issue.details.repairable -or $doctor.workspace_id -ne $created.workspace_id -or
        [string]$doctor.workspace_revision -ne $baseline[1] -or
        (@($issue.details.missing_tables) -join ',') -cne 'workspace_settings' -or
        (@($normalOpen.error.details.missing_tables) -join ',') -cne 'workspace_settings' -or
        (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash -ne $hashAfterFault) {
        throw '安装版缺表诊断与导入阻止条件不一致，或检查修改了测试数据库。'
    }
    $repaired = Invoke-ResearchCli @('workspace','repair-schema','--confirmed') -WorkspacePath $schemaWorkspace
    $backupPath = $repaired.data.database_backup
    if (!$repaired.data.repaired -or !$backupPath -or ![IO.File]::Exists($backupPath) -or
        (Get-FileHash -LiteralPath $backupPath -Algorithm SHA256).Hash -ne $repaired.data.database_backup_sha256) {
        throw '修复前数据库副本缺失或散列不一致。'
    }
    $saved = [ResearchAtlasAcceptance.SqliteFixture]::ReadIdentity($backupPath)
    $after = [ResearchAtlasAcceptance.SqliteFixture]::ReadIdentity($database)
    if (($saved -join ',') -cne "$($baseline[0]),$($baseline[1]),0" -or
        ($after -join ',') -cne ($baseline -join ',')) {
        throw '修复前副本和修复后的设置表、工作区身份或修订不符合预期。'
    }
    $retryOptions = if ($CataloguePackage) { @{path=$CataloguePackage} } else { $options }
    $preview = Invoke-ResearchCli @('import','preview') $retryOptions -WorkspacePath $schemaWorkspace
    $retryOptions.plan = $preview.data.plan
    $applied = Invoke-ResearchCli @('import','apply') $retryOptions -WorkspacePath $schemaWorkspace
    $healthy = (Invoke-ResearchCli @('workspace','doctor') -WorkspacePath $schemaWorkspace).data
    $preserved = (Invoke-ResearchCli @('category','get','--id',$existingCategory) -WorkspacePath $schemaWorkspace).data
    if (!$applied.data.changed -or !$healthy.healthy -or $applied.workspace_id -ne $created.workspace_id -or
        $preserved.fields.title -cne '修复前已有的分类' -or $preserved.revision -ne 1) {
        throw '同一工作区修复后未能成功导入并通过诊断。'
    }
    if ($CataloguePackage) {
        $info = (Invoke-ResearchCli @('workspace','info') -WorkspacePath $schemaWorkspace).data
        $sections = (Invoke-ResearchCli @('section','list') @{limit=1} -WorkspacePath $schemaWorkspace).data.items
        $content = @(Get-ChildItem -LiteralPath (Join-Path $schemaWorkspace 'content') -Recurse -File -Force)
        if ($info.category_count -ne 2702 -or $info.topic_count -ne 0 -or $sections.Count -gt 0 -or $content.Count -gt 0) {
            throw '修复后实际目录 ZIP 应新增 2701 个树节点，并保留修复前已有分类。'
        }
    }
    $null = Invoke-ResearchCli @('workspace','save-constraints') @{settings=@{goal='核对已有科研约束的保护规则'}} -WorkspacePath $schemaWorkspace
    [ResearchAtlasAcceptance.SqliteFixture]::RemoveSettings($database)
    $protectedHash = (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash
    $protectedDoctor = (Invoke-ResearchCli @('workspace','doctor') -WorkspacePath $schemaWorkspace).data
    $protectedIssue = $protectedDoctor.issues | Where-Object code -eq 'WORKSPACE_SCHEMA_INCOMPLETE' | Select-Object -First 1
    $null = Invoke-ResearchCli @('workspace','repair-schema','--confirmed') $null 'WORKSPACE_SETTINGS_RECOVERY_REQUIRED' -WorkspacePath $schemaWorkspace
    if (!$protectedIssue -or $protectedIssue.details.repairable -or
        (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash -ne $protectedHash) {
        throw '已有科研约束的工作区缺表后，应拒绝补齐空表并保留原库字节。'
    }
    return [pscustomobject]@{
        WorkspaceId = $created.workspace_id
        DatabaseBackup = $backupPath
        DatabaseBackupSha256 = $repaired.data.database_backup_sha256
        ImportOperationId = $applied.data.operation_id
        UsedCataloguePackage = [bool]$CataloguePackage
        WorkspaceRevision = $applied.workspace_revision
        SavedSettingsProtected = $true
    }
}

function Test-InstalledBackupRestore([string]$Direction, [string]$Section, [string]$AttachmentId) {
    $task = (Invoke-ResearchCli @('task','create') @{target_id=$Direction;create_topics=$true}).data
    $taskId = $task.payload.task_id
    $source = Invoke-ResearchCli @('workspace','info')
    $sourceBody = (Invoke-ResearchCli @('section','get','--id',$Section)).data
    $sourceHistory = (Invoke-ResearchCli @('history','list','--record-id',$Section)).data.items
    $sourceAttachment = (Invoke-ResearchCli @('attachment','location','--id',$AttachmentId)).data.path
    $sourceAttachmentHash = (Get-FileHash -LiteralPath $sourceAttachment -Algorithm SHA256).Hash
    $backup = Join-Path $root '完整备份验收.zip'
    $null = Invoke-ResearchCli @('workspace','backup') @{path=$backup}
    $preview = (Invoke-ResearchCli @('workspace','backup-inspect','--path',$backup)).data
    if (!$taskId -or $task.status -ne 'open' -or !$sourceBody.body -or !$sourceHistory.Count -or
        $preview.workspace_id -ne $source.workspace_id -or $preview.workspace_revision -ne $source.workspace_revision) {
        throw '完整备份测试源、任务或备份预览身份不完整。'
    }
    $plan = @{plan=$preview.plan}
    $restoredPath = Join-Path $root '恢复原工作区'
    $independentPath = Join-Path $root '恢复独立副本'
    $restored = Invoke-ResearchCli @('workspace','restore','--backup-file',$backup) $plan -WorkspacePath $restoredPath
    $copy = Invoke-ResearchCli @('workspace','restore','--independent','--backup-file',$backup) $plan -WorkspacePath $independentPath
    if ($restored.workspace_id -ne $source.workspace_id -or !$copy.workspace_id -or $copy.workspace_id -eq $source.workspace_id) {
        throw '原样恢复或独立恢复后的工作区身份错误。'
    }
    foreach ($restoredWorkspace in @($restoredPath, $independentPath)) {
        $body = (Invoke-ResearchCli @('section','get','--id',$Section) -WorkspacePath $restoredWorkspace).data
        $history = (Invoke-ResearchCli @('history','list','--record-id',$Section) -WorkspacePath $restoredWorkspace).data.items
        $file = (Invoke-ResearchCli @('attachment','location','--id',$AttachmentId) -WorkspacePath $restoredWorkspace).data.path
        $report = (Invoke-ResearchCli @('workspace','doctor') -WorkspacePath $restoredWorkspace).data
        if (!$report.healthy -or $body.body -cne $sourceBody.body -or $body.record.body_hash -ne $sourceBody.record.body_hash -or
            ($history.operation_id -join ',') -cne ($sourceHistory.operation_id -join ',') -or $file -eq $sourceAttachment -or
            (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $sourceAttachmentHash) {
            throw '恢复后的正文、历史或附件字节与原工作区不一致。'
        }
    }
    $kept = (Invoke-ResearchCli @('task','get','--id',$taskId) -WorkspacePath $restoredPath).data
    $null = Invoke-ResearchCli @('task','get','--id',$taskId) $null 'TASK_NOT_FOUND' -WorkspacePath $independentPath
    if ($kept.status -ne 'open' -or $kept.payload_hash -ne $task.payload_hash) {
        throw '恢复原工作区后未能读取原任务授权。'
    }
    return [pscustomobject]@{
        BackupSha256 = (Get-FileHash -LiteralPath $backup -Algorithm SHA256).Hash
        RestoredWorkspaceId = $restored.workspace_id
        IndependentWorkspaceId = $copy.workspace_id
        PreservedBodySha256 = $sourceBody.record.body_hash
        PreservedAttachmentSha256 = $sourceAttachmentHash
        OriginalTaskId = $taskId
        IndependentTaskExcluded = $true
    }
}

function New-TopicAcceptanceZip([System.Collections.IDictionary]$Payload, [string]$Topic, [string]$PdfName, [string]$PdfContent) {
    $id = [guid]::NewGuid().ToString()
    $layout = Join-Path $root $id
    $archive = Join-Path $root "$id.zip"
    $assets = Join-Path $layout 'assets'
    $null = New-Item -ItemType Directory -Path $assets -Force
    $pdf = Join-Path $assets $PdfName
    [IO.File]::WriteAllText($pdf, $PdfContent)
    $sha = (Get-FileHash -LiteralPath $pdf -Algorithm SHA256).Hash.ToLowerInvariant()
    $Payload.manifest.package_id = $id
    $Payload.records[0].fields.title = $Topic
    $Payload.records += @(
        @{record_key='pdf';kind='attachment';op='create';fields=@{
            display_name=$PdfName;asset_file="assets/$PdfName";sha256=$sha;size_bytes=(Get-Item -LiteralPath $pdf).Length
        }},
        @{record_key='paper_pdf';kind='relation';op='create';fields=@{
            relation_type='attachment_link';from=@{local='paper'};from_type='reference'
            to=@{local='pdf'};to_type='attachment'
        }}
    )
    ConvertTo-Json -InputObject $Payload -Depth 20 | Set-Content -LiteralPath (Join-Path $layout 'package.json') -Encoding utf8NoBOM
    [IO.Compression.ZipFile]::CreateFromDirectory($layout, $archive)
    return [pscustomobject]@{Path=$archive; AttachmentSha256=$sha}
}

function Test-InstalledTopicImport {
    $topicWorkspace = Join-Path $root '定向选题验收'
    $example = Join-Path $project 'docs\v0.1.4\examples\最小选题导入.json'
    $null = Invoke-ResearchCli @('workspace','create','--name','定向选题验收') -WorkspacePath $topicWorkspace
    $direction = (Invoke-ResearchCli @('category','create') @{
        fields=@{title='共享文献验收方向';role='direction'}
    } -WorkspacePath $topicWorkspace).data.data.results[0].id

    $options = @{path=$example;target_parent_id=$direction;topics_only=$true}
    $options.plan = (Invoke-ResearchCli @('import','preview') $options -WorkspacePath $topicWorkspace).data.plan
    $first = (Invoke-ResearchCli @('import','apply') $options -WorkspacePath $topicWorkspace).data
    $reference = ($first.data.report.records | Where-Object record_key -ceq 'paper').target.id
    $sectionId = ($first.data.report.records | Where-Object record_key -ceq 'overview').target.id
    $body = (Invoke-ResearchCli @('section','get','--id',$sectionId) -WorkspacePath $topicWorkspace).data
    if (!$reference -or $body.body -notlike '*竞争窗口*') { throw '单文件 JSON 未恢复文献和内嵌正文。' }

    $firstPdf = "%PDF-1.4`n% ResearchAtlas fixture A`n%%EOF`n"
    $secondPdf = "%PDF-1.4`n% ResearchAtlas fixture B`n%%EOF`n"
    $zip = New-TopicAcceptanceZip (Get-Content -LiteralPath $example -Raw | ConvertFrom-Json -AsHashtable) '带文献附件的选题' 'paper.pdf' $firstPdf
    $same = New-TopicAcceptanceZip (Get-Content -LiteralPath $example -Raw | ConvertFrom-Json -AsHashtable) '同一个 PDF 的选题' 'renamed.pdf' $firstPdf
    $different = New-TopicAcceptanceZip (Get-Content -LiteralPath $example -Raw | ConvertFrom-Json -AsHashtable) '带另一版本 PDF 的选题' 'version-b.pdf' $secondPdf
    foreach ($source in @($zip, $same)) {
        $options = @{path=$source.Path;target_parent_id=$direction;topics_only=$true}
        $options.plan = (Invoke-ResearchCli @('import','preview') $options -WorkspacePath $topicWorkspace).data.plan
        $applied = (Invoke-ResearchCli @('import','apply') $options -WorkspacePath $topicWorkspace).data
        $paper = $applied.data.report.records | Where-Object record_key -ceq 'paper'
        if ($paper.action -ne 'reuse' -or $paper.target.id -ne $reference) { throw '同 DOI 选题 ZIP 没有复用原文献。' }
    }
    $materials = @{owner_id=$reference;to_types=@('attachment');direct_only=$true}
    $sharedPdf = (Invoke-ResearchCli @('relation','materials') $materials -WorkspacePath $topicWorkspace).data.items
    if (@($sharedPdf).Count -ne 1 -or $sharedPdf[0].availability -ne 'available' -or
        $sharedPdf[0].to.fields.sha256 -cne $zip.AttachmentSha256) {
        throw '同字节改名的 PDF 未复用为同一条可用附件关联。'
    }

    $options = @{path=$different.Path;target_parent_id=$direction;topics_only=$true}
    $beforeConflict = Invoke-ResearchCli @('workspace','info') -WorkspacePath $topicWorkspace
    $conflict = (Invoke-ResearchCli @('import','preview') $options 'REFERENCE_REVIEW_REQUIRED' -WorkspacePath $topicWorkspace).error.details.conflicts |
        Where-Object record_key -ceq 'paper'
    if (!($conflict.candidates | Where-Object { $_.id -eq $reference -and $_.pdf_differs })) {
        throw '不同字节的 PDF 未返回原文献和版本冲突。'
    }
    $afterConflict = Invoke-ResearchCli @('workspace','info') -WorkspacePath $topicWorkspace
    if ($afterConflict.workspace_revision -ne $beforeConflict.workspace_revision) { throw '冲突预览修改了工作区。' }
    $options.reference_choices = @{paper=@{action='reuse';id=$reference;keep_incoming_pdfs=$true}}
    $options.plan = (Invoke-ResearchCli @('import','preview') $options -WorkspacePath $topicWorkspace).data.plan
    $null = Invoke-ResearchCli @('import','apply') $options -WorkspacePath $topicWorkspace
    $versions = (Invoke-ResearchCli @('relation','materials') $materials -WorkspacePath $topicWorkspace).data.items
    $hashes = foreach ($version in $versions) {
        $path = (Invoke-ResearchCli @('attachment','location','--id',$version.to.id) -WorkspacePath $topicWorkspace).data.path
        (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    $citations = (Invoke-ResearchCli @('relation','materials') @{
        owner_id=$direction;to_types=@('reference')
    } -WorkspacePath $topicWorkspace).data.items
    $info = (Invoke-ResearchCli @('workspace','info') -WorkspacePath $topicWorkspace).data
    if ($info.reference_count -ne 1 -or $info.topic_count -ne 4 -or
        @($hashes).Count -ne 2 -or $zip.AttachmentSha256 -cnotin $hashes -or $different.AttachmentSha256 -cnotin $hashes -or
        @($citations).Count -ne 4 -or (@($citations.owner.id | Sort-Object -Unique)).Count -ne 4 -or
        ($citations | Where-Object { $_.to.id -ne $reference })) {
        throw '保留两版 PDF 或方向汇总中的四处独立引用不正确。'
    }
    return [pscustomobject]@{
        ReferenceId=$reference
        FirstImportOperationId=$first.operation_id
        CitationCount=@($citations).Count
        AssetSha256=@($hashes | Sort-Object)
        JsonSha256=(Get-FileHash -LiteralPath $example -Algorithm SHA256).Hash
        ZipSha256=@(@($zip,$same,$different) | ForEach-Object { (Get-FileHash -LiteralPath $_.Path -Algorithm SHA256).Hash })
    }
}

function Test-InstalledHistoricalBodyRestore {
    $recordId = (Invoke-ResearchCli @('resource','add') @{
        fields=@{title='历史正文验收资料';type='dataset'}
        body='初始正文'
    }).data.data.results[0].id
    $record = (Invoke-ResearchCli @('resource','get','--id',$recordId)).data.record
    $path = Join-Path $workspace $record.body_path
    $historical = "历史正文`r`n保留原始换行`r`n"
    [IO.File]::WriteAllText($path, $historical, [Text.UTF8Encoding]::new($true))
    $historicalSha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
    $registered = (Invoke-ResearchCli @('resource','get','--id',$recordId)).data.record
    if ($registered.body_hash -cne $historicalSha256) { throw '历史正文的 BOM 与 CRLF 未按磁盘字节登记。' }

    $edit = (Invoke-ResearchCli @('resource','set-content') @{
        id=$recordId;expect_revision=$registered.revision;expect_body_hash=$registered.body_hash;body='打开历史窗口时的正文'
    }).data
    $first = $edit.data.results[0]
    $restore = @{batch_id=$edit.operation_id;record_id=$recordId;expect_body_hash=$first.body_hash}
    $history = (Invoke-ResearchCli @('history','body') @{operation_id=$edit.operation_id;record_id=$recordId}).data
    if ($history.entry.before.body_hash -cne $historicalSha256 -or
        $history.body -cne ([string][char]0xFEFF + $historical)) {
        throw '此次历史修订未绑定原始正文。'
    }

    [IO.File]::WriteAllText($path, '外部编辑尚未登记')
    $externalSha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
    $null = Invoke-ResearchCli @('history','restore-body') $restore 'BODY_CONFLICT'
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -cne $externalSha256) {
        throw '拒绝历史恢复时外部正文被改动。'
    }
    $confirmed = (Invoke-ResearchCli @('resource','get','--id',$recordId)).data.record
    $restore.expect_body_hash = $confirmed.body_hash
    $latest = (Invoke-ResearchCli @('resource','set-content') @{
        id=$recordId;expect_revision=$confirmed.revision;expect_body_hash=$confirmed.body_hash;body='确认后另一进程的新正文'
    }).data.data.results[0]
    $null = Invoke-ResearchCli @('history','restore-body') $restore 'BODY_CONFLICT'
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() -cne $latest.body_hash) {
        throw '过期确认覆盖了后来提交的正文。'
    }

    $restore.expect_body_hash = $latest.body_hash
    $title = '恢复前刚提交的新标题'
    $null = Invoke-ResearchCli @('resource','update') @{
        id=$recordId;expect_revision=$latest.revision;fields=@{title=$title}
    }
    $restored = (Invoke-ResearchCli @('history','restore-body') $restore).data
    $restoredRecord = $restored.data.record
    if (!$restored.changed -or $restoredRecord.fields.title -cne $title -or
        $restoredRecord.body_hash -cne $historicalSha256 -or
        (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() -cne $historicalSha256) {
        throw '历史正文恢复改变了最新标题或原始文件字节。'
    }
    $restore.expect_body_hash = $restoredRecord.body_hash
    $again = (Invoke-ResearchCli @('history','restore-body') $restore).data
    if ($again.changed -or $again.data.record.revision -ne $restoredRecord.revision -or
        $again.workspace_revision -ne $restored.workspace_revision) {
        throw '正文已经一致时，重复恢复不应增加修订。'
    }

    return [pscustomobject]@{
        RecordId=$recordId
        HistoryOperationId=$edit.operation_id
        RestoreOperationId=$restored.operation_id
        HistoricalSha256=$historicalSha256
        RestoredRevision=$restoredRecord.revision
        ConflictsRejected=2
        MetadataPreserved=$true
        RepeatCreatedRevision=$false
    }
}

$previousEncoding = $OutputEncoding
$previousConsoleEncoding = [Console]::OutputEncoding
$previousWebView = $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
$previousWebViewProfile = $env:WEBVIEW2_USER_DATA_FOLDER
$previousApplicationProfile = $env:RESEARCHATLAS_APP_CONFIG_DIR
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = $OutputEncoding

try {
    $setup = Start-Process -FilePath $Installer -ArgumentList '/S', "/D=$application" -WindowStyle Hidden -Wait -PassThru
    if ($setup.ExitCode -ne 0 -or !(Test-Path -LiteralPath $gui) -or !(Test-Path -LiteralPath $cli)) {
        throw '安装后找不到桌面程序或 CLI。'
    }
    # Older desktop builds ignore the override and can open the user's last workspace.
    if (![Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($gui)).Contains('RESEARCHATLAS_APP_CONFIG_DIR')) {
        throw '此安装包不支持隔离应用配置。请从当前源码构建后重新验收。'
    }
    $installedCliSha256 = (Get-FileHash -LiteralPath $cli -Algorithm SHA256).Hash
    Copy-Item -LiteralPath $cli -Destination $postUninstallCli
    if ((Get-FileHash -LiteralPath $postUninstallCli -Algorithm SHA256).Hash -ne $installedCliSha256) {
        throw '卸载后用于复核工作区的 CLI 副本与安装版不同。'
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
    $importHistory = Invoke-ResearchCli @('history','import-list')
    $importReceipt = $importHistory.data.items[0]
    $importDetails = Invoke-ResearchCli @('history','import-detail','--operation-id',$importReceipt.operation_id)
    if ($importReceipt.operation_id -ne $imported.data.operation_id -or
        $importReceipt.package_id -ne $imported.data.data.package_id -or
        $importDetails.data.total -ne $imported.data.data.report.records.Count -or !$importDetails.data.changed) {
        throw '安装版导入历史与提交结果不符。'
    }
    $directions = Invoke-ResearchCli @('category','tree')
    $direction = $directions.data | Where-Object {$_.record.fields.role -eq 'direction'} | Select-Object -First 1
    $sections = Invoke-ResearchCli @('section','list','--scope-id',$direction.record.id)
    $updateTarget = $sections.data.items | Where-Object { $_.body_hash -and !$_.fields.personal } | Select-Object -First 1
    $updateScope = @{roots=@($updateTarget.id);update_bodies=$true}
    $updateDirectory = Join-Path $root '增量更新底稿'
    $updateExport = Invoke-ResearchCli @('export','package') @{path=$updateDirectory;format='directory';scope=$updateScope}
    $updateRecord = (Get-Content -LiteralPath (Join-Path $updateDirectory 'records.json') -Raw -Encoding UTF8 | ConvertFrom-Json).records[0]
    $updateImportPreview = Invoke-ResearchCli @('import','preview') @{path=$updateDirectory}
    if ($updateExport.data.preview.package_type -ne 'update' -or
        $updateRecord.id -ne $updateTarget.id -or $updateRecord.expect_revision -ne $updateTarget.revision -or
        $updateRecord.expect_body_hash -ne $updateTarget.body_hash -or
        @($updateRecord.fields.PSObject.Properties).Count -ne 0 -or $updateImportPreview.data.report.intent -ne 'exchange') {
        throw '安装版增量更新底稿的来源或正文基线不一致。'
    }
    $historyDirectory = Join-Path $root '含历史的标准包'
    $withHistory = Invoke-ResearchCli @('export','package') @{
        path=$historyDirectory;format='directory';
        scope=@{roots=@($direction.record.id);history=$true;specifications=$true;asset_bytes=$false}
    }
    $historyReport = Get-Content -LiteralPath (Join-Path $historyDirectory 'reports/history.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($historyReport.changes.Count -lt 1 -or $withHistory.data.preview.history.changes -ne $historyReport.changes.Count -or
        !$withHistory.data.preview.includes_specifications -or
        !(Test-Path -LiteralPath (Join-Path $historyDirectory 'specifications/records.schema.json') -PathType Leaf)) {
        throw '安装版标准包的修订清单或接口规范不一致。'
    }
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
    $reportScope = @{roots=@($direction.record.id)}
    foreach ($layout in @('objects', 'sections')) {
        $splitPath = Join-Path $root "多文件报告-$layout"
        $splitPreview = Invoke-ResearchCli @('export','preview') @{format="markdown_$layout";scope=$reportScope}
        $split = Invoke-ResearchCli @('export',"markdown-$layout") @{path=$splitPath;scope=$reportScope}
        $splitIndex = Get-Content -LiteralPath $split.data.index_path -Encoding UTF8 -Raw
        $pages = @(Get-ChildItem -LiteralPath (Join-Path $splitPath 'pages') -Filter '*.md' -File)
        $splitAssets = @(Get-ChildItem -LiteralPath $split.data.attachment_directory -File)
        if ($split.data.report_files -ne $splitPreview.data.report_files -or
            $split.data.bytes -ne $splitPreview.data.bytes -or $split.data.report_files -ne ($pages.Count + 1) -or
            !$splitIndex.Contains('pages/') -or $splitAssets.Count -ne 1 -or
            (Get-FileHash -LiteralPath $splitAssets[0].FullName).Hash -ne (Get-FileHash -LiteralPath $sourceAsset).Hash) {
            throw '安装版 Markdown 多文件报告校验失败。'
        }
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
    $activeEvaluation = Invoke-ResearchCli @('evaluation','get','--id',$direction.record.fields.current_evaluation_id)
    $scoreSnapshot = $activeEvaluation.data.fields.template_snapshot
    $otherDirection = [guid]::NewGuid().ToString()
    $null = Invoke-ResearchCli @('category','create','--id',$otherDirection,'--role','direction','--title','合成比较方向')
    $other = Invoke-ResearchCli @('category','get','--id',$otherDirection)
    $templateRequest = @{
        owner_id=$otherDirection;expect_revision=$other.data.revision
        template_id='c749cc33-64c3-4427-9587-0fe32e321002';template_version=1
    }
    $templateRequest.expect_workspace_revision = (Invoke-ResearchCli @('template','application-preview') $templateRequest).data.workspace_revision
    $templateRequest.confirmed = $true
    $null = Invoke-ResearchCli @('template','apply-version') $templateRequest
    foreach ($score in @(4, 8)) {
        $comparisonEvaluation = [guid]::NewGuid().ToString()
        $null = Invoke-ResearchCli @('batch','apply') @{operations=@(@{
            action='create';kind='evaluation';id=$comparisonEvaluation;
            fields=@{owner_id=$otherDirection;owner_type='category';owner_role_at_evaluation='direction';
                template_snapshot=$scoreSnapshot;scores=@(@{dimension_key=$scoreSnapshot.dimensions[0].key;value=$score})}
        })}
        $other = Invoke-ResearchCli @('category','get','--id',$otherDirection)
        $null = Invoke-ResearchCli @('evaluation','set-current') @{
            owner_id=$otherDirection;evaluation_id=$comparisonEvaluation;expect_revision=$other.data.revision
        }
    }
    $comparisonIds = @($direction.record.id, $otherDirection)
    $comparison = Invoke-ResearchCli @('evaluation','compare') @{ids=$comparisonIds}
    $ranks = Invoke-ResearchCli @('evaluation','rank-changes') @{
        ids=$comparisonIds;expect_workspace_revision=$comparison.data.workspace_revision
    }
    $otherRank = $ranks.data.rows | Where-Object owner_id -eq $otherDirection
    $chartPoint = $comparison.data.items[1].chart_dimensions.PSObject.Properties[$scoreSnapshot.dimensions[0].key].Value
    if (!$comparison.data.comparable -or $chartPoint.normalized -ne 8 -or $ranks.data.cohort_size -ne 2 -or
        $otherRank.before_rank -ne 2 -or $otherRank.current_rank -ne 1) {
        throw '安装版评估图表或历史排名校验失败。'
    }
    $moveTarget = [guid]::NewGuid().ToString()
    $null = Invoke-ResearchCli @('category','create','--id',$moveTarget,'--role','branch','--title','合成移动目标')
    $moveRequest = @{ids=$comparisonIds;parent_id=$moveTarget}
    $movePreview = Invoke-ResearchCli @('category','tree-move-preview') @{move=$moveRequest}
    $moved = Invoke-ResearchCli @('category','tree-move-apply') @{
        move=$moveRequest;plan=$movePreview.data.plan;expect_workspace_revision=$movePreview.data.workspace_revision
    }
    $movedTree = Invoke-ResearchCli @('category','tree','--root',$moveTarget,'--depth','1')
    $movedChildren = @($movedTree.data | Where-Object depth -eq 1 | ForEach-Object {$_.record.id})
    if (!$moved.data.changed -or ($movedChildren -join ',') -ne ($comparisonIds -join ',')) {
        throw '安装版分类树批量移动校验失败。'
    }
    $foundScope = Invoke-ResearchCli @('category','get','--id',$moveTarget)
    $null = Invoke-ResearchCli @('batch','apply') @{operations=@(@{
        action='archive';id=$moveTarget;archived=$true;expect_revision=$foundScope.data.revision
    })}
    $scopedSearch = @{query='前沿';kind='section';scope_id=$moveTarget}
    $hiddenMatches = Invoke-ResearchCli @('search','query') $scopedSearch
    $scopedSearch.include_archived = $true
    $archivedMatches = Invoke-ResearchCli @('search','query') $scopedSearch
    if ($hiddenMatches.data.items.Count -ne 0 -or $archivedMatches.data.items.Count -lt 1 -or
        @($archivedMatches.data.items | Where-Object { !$_.archived }).Count -ne 0) {
        throw '安装版归档分支搜索校验失败。'
    }
    $archivedParent = Invoke-ResearchCli @('category','get','--id',$moveTarget)
    $deleteBranch = @{operations=@(@{action='delete';id=$moveTarget;expect_revision=$archivedParent.data.revision;confirmed=$true})}
    $deleteBranch.expect_workspace_revision = (Invoke-ResearchCli @('batch','preview') $deleteBranch).data.workspace_revision
    $null = Invoke-ResearchCli @('batch','apply') $deleteBranch
    $deletedDirection = Invoke-ResearchCli @('category','get','--id',$otherDirection)
    $restoreMutation = @{action='restore';id=$otherDirection;expect_revision=$deletedDirection.data.revision;descendants=$true}
    $restoreRequest = @{operations=@($restoreMutation)}
    $null = Invoke-ResearchCli @('batch','preview') $restoreRequest 'INVALID_PARENT'
    $restoreMutation.to_root = $true
    $restoreRequest.expect_workspace_revision = (Invoke-ResearchCli @('batch','preview') $restoreRequest).data.workspace_revision
    $null = Invoke-ResearchCli @('batch','apply') $restoreRequest
    $restoredDirection = Invoke-ResearchCli @('category','get','--id',$otherDirection)
    $deletedParent = Invoke-ResearchCli @('category','get','--id',$moveTarget)
    if ($restoredDirection.data.scope_id -or $restoredDirection.data.deleted_at -or !$deletedParent.data.deleted_at) {
        throw '安装版回收站异地恢复校验失败。'
    }
    $folderId = [guid]::NewGuid().ToString()
    $null = Invoke-ResearchCli @('batch','apply') @{operations=@(@{
        action='create';kind='attachment_folder';id=$folderId;
        fields=@{title='附件管理验收';owner_id=$otherDirection;owner_type='category'}
    })}
    $batchInputs = @('批量甲.txt', '批量乙.txt') | ForEach-Object {
        $inputPath = Join-Path $root $_
        Set-Content -LiteralPath $inputPath -Value "合成附件 $_" -Encoding utf8NoBOM
        $inputPath
    }
    $null = Invoke-ResearchCli @('attachment','add') @{owner_id=$otherDirection;folder_id=$folderId;paths=@($batchInputs)}
    $savedLinks = (Invoke-ResearchCli @('relation','list') @{scope_id=$otherDirection}).data.items |
        Where-Object { $_.fields.relation_type -eq 'attachment_link' -and $_.fields.folder_id -eq $folderId }
    $batchDestination = Join-Path $root '批量另存验收'
    $attachmentBatch = Invoke-ResearchCli @('attachment','export-many') @{
        owner_id=$otherDirection;link_ids=@($savedLinks.id);path=$batchDestination
    }
    if ($attachmentBatch.data.records -ne 2) { throw '批量另存记录数不符。' }
    foreach ($inputPath in $batchInputs) {
        $copy = Join-Path $batchDestination (Split-Path -Leaf $inputPath)
        if ((Get-FileHash -LiteralPath $copy).Hash -ne (Get-FileHash -LiteralPath $inputPath).Hash) {
            throw '安装版批量另存附件的字节校验失败。'
        }
    }

    $folder = (Invoke-ResearchCli @('attachment','folders') @{owner_id=$otherDirection}).data |
        Where-Object id -eq $folderId
    $removeFolder = @{operations=@(@{
        action='delete';id=$folderId;expect_revision=$folder.revision;attachment_disposition='move_to_parent'
    })}
    $folderPreview = (Invoke-ResearchCli @('batch','preview') $removeFolder).data
    if ($folderPreview.results[0].folder_count -ne 1 -or $folderPreview.results[0].attachments.Count -ne 2) {
        throw '附件文件夹删除预览的影响范围不符。'
    }
    $removeFolder.operations[0].confirmed = $true
    $removeFolder.expect_workspace_revision = $folderPreview.workspace_revision
    $null = Invoke-ResearchCli @('batch','apply') $removeFolder
    $remainingFolders = (Invoke-ResearchCli @('attachment','folders') @{owner_id=$otherDirection}).data
    if ($remainingFolders | Where-Object id -eq $folderId) { throw '已回收文件夹仍显示在附件列表中。' }
    foreach ($savedLink in $savedLinks) {
        $relocated = (Invoke-ResearchCli @('relation','get','--id',$savedLink.id)).data
        if ($relocated.deleted_at -or $relocated.fields.folder_id -or $relocated.fields.to_id -ne $savedLink.fields.to_id) {
            throw '附件文件夹回收后，关联未正确移动到附件根目录。'
        }
    }

    $summaryTopic = [guid]::NewGuid().ToString()
    $summaryLink = [guid]::NewGuid().ToString()
    $null = Invoke-ResearchCli @('batch','apply') @{operations=@(
        @{action='create';id=$summaryTopic;kind='topic';fields=@{title='汇总验收选题';direction_id=$otherDirection}},
        @{action='create';id=$summaryLink;kind='relation';fields=@{
            from_id=$summaryTopic;from_type='topic';to_id=$savedLinks[0].fields.to_id;to_type='attachment';
            relation_type='attachment_link';display_name_override='选题内的共享附件'
        }}
    )}
    $aggregate = (Invoke-ResearchCli @('relation','materials') @{owner_id=$otherDirection;to_types=@('attachment')}).data
    $topicAttachment = $aggregate.items | Where-Object { $_.link.id -eq $summaryLink }
    if ($aggregate.items.Count -ne 3 -or $topicAttachment.owner.id -ne $summaryTopic -or
        $topicAttachment.owner_path[-1] -ne '汇总验收选题' -or $topicAttachment.availability -ne 'available' -or
        $topicAttachment.link.fields.display_name_override -ne '选题内的共享附件') {
        throw '安装版材料汇总的实际所有者、显示名称或共享附件校验失败。'
    }

    $storedId = $topicAttachment.to.id
    $assetBefore = (Invoke-ResearchCli @('attachment','get','--id',$storedId)).data
    $storedPath = (Invoke-ResearchCli @('attachment','location','--id',$storedId)).data.path
    $storageStream = [IO.File]::OpenRead($storedPath)
    try { $storedHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($storageStream)) }
    finally { $storageStream.Dispose() }
    $null = Invoke-ResearchCli @('batch','apply') @{operations=@(@{
        action='update';id=$storedId;expect_revision=$assetBefore.record.revision;
        fields=@{display_name='共享资料名称';description='共享文件说明';source_note='合成来源';tags=@('验收标签')}
    })}
    $assetAfter = (Invoke-ResearchCli @('attachment','get','--id',$storedId)).data
    $pathAfter = (Invoke-ResearchCli @('attachment','location','--id',$storedId)).data.path
    $linkAfter = (Invoke-ResearchCli @('relation','get','--id',$summaryLink)).data
    if ($storedHash -ne $assetAfter.asset.sha256 -or $pathAfter -ne $storedPath -or
        $assetAfter.asset.revision -ne $assetBefore.asset.revision -or
        $assetAfter.record.fields.display_name -ne '共享资料名称' -or
        $assetAfter.record.fields.source_note -ne '合成来源' -or
        $linkAfter.fields.display_name_override -ne '选题内的共享附件') {
        throw '安装版附件资料保存或存储原件定位校验失败。'
    }

    $resourceId = [guid]::NewGuid().ToString()
    $resourceFolder = [guid]::NewGuid().ToString()
    $resourceLink = [guid]::NewGuid().ToString()
    $null = Invoke-ResearchCli @('batch','apply') @{operations=@(
        @{action='create';id=$resourceId;kind='resource';fields=@{
            title='合成数据集';type='dataset';version='版本 2';release_date='2020-02-29';license='使用条件';
            organization='合成机构';keywords=@('资料检索词');verification_status='partially_verified'
        }},
        @{action='create';id=$resourceLink;kind='relation';fields=@{
            from_id=$otherDirection;from_type='category';to_id=$resourceId;to_type='resource';
            relation_type='resource_link';note='方向在此处引用数据集'
        }},
        @{action='create';id=$resourceFolder;kind='attachment_folder';fields=@{
            title='数据文件';owner_id=$resourceId;owner_type='resource'
        }}
    )}
    $null = Invoke-ResearchCli @('attachment','add') @{owner_id=$resourceId;folder_id=$resourceFolder;paths=@($batchInputs[0])}
    $resourceDetails = (Invoke-ResearchCli @('resource','get','--id',$resourceId)).data
    $resourceAttachments = (Invoke-ResearchCli @('relation','list') @{scope_id=$resourceId}).data.items
    $resourceRelation = (Invoke-ResearchCli @('relation','get','--id',$resourceLink)).data
    if ($resourceDetails.record.fields.version -ne '版本 2' -or $resourceDetails.record.fields.verification_status -ne 'partially_verified' -or
        $resourceAttachments.Count -ne 1 -or $resourceAttachments[0].fields.folder_id -ne $resourceFolder -or
        $resourceAttachments[0].fields.from_type -ne 'resource' -or
        $resourceRelation.fields.note -ne '方向在此处引用数据集') {
        throw '安装版科研资源资料、方向备注或附件归属校验失败。'
    }

    $usageSection = (Invoke-ResearchCli @('section','list','--scope-id',$otherDirection)).data.items[0]
    $usageBody = "[测试数据][asset]`n`n[asset]: attachment:$storedId`n"
    $null = Invoke-ResearchCli @('section','set-content') @{
        id=$usageSection.id;expect_revision=$usageSection.revision;expect_body_hash=$usageSection.body_hash;body=$usageBody
    }
    $usagePreview = (Invoke-ResearchCli @('attachment','references','--id',$storedId)).data
    if ($usagePreview.attachment_usage.structured.Count -ne 3 -or
        !($usagePreview.attachment_usage.structured | Where-Object { $_.owner.id -eq $usageSection.id }) -or
        $usagePreview.attachment_usage.markdown.Count -ne 1 -or
        $usagePreview.attachment_usage.markdown[0].owner.id -ne $usageSection.id -or
        $usagePreview.attachment_usage.markdown[0].lines[0] -ne 1) {
        throw '安装版附件结构化引用或 Markdown 影响范围校验失败。'
    }
    $removeAttachment = @{
        expect_revision=$usagePreview.attachment_usage.attachment_revision;
        expect_workspace_revision=$usagePreview.workspace_revision;confirmed=$true
    }
    $null = Invoke-ResearchCli @('attachment','delete','--id',$storedId) $removeAttachment 'CONFIRMATION_REQUIRED'
    $removeAttachment.attachment_usage_token = $usagePreview.attachment_usage_token
    $deleted = (Invoke-ResearchCli @('attachment','delete','--id',$storedId) $removeAttachment).data.data.results[0].deleted_records[0]
    $stillLinked = (Invoke-ResearchCli @('relation','get','--id',$summaryLink)).data
    if (!$deleted.deleted_at -or $stillLinked.deleted_at -or ![IO.File]::Exists($storedPath)) {
        throw '安装版附件回收或原件保留校验失败。'
    }
    $null = Invoke-ResearchCli @('attachment','restore','--id',$storedId) @{expect_revision=$deleted.revision}
    $restoredLocation = (Invoke-ResearchCli @('attachment','location','--id',$storedId)).data.path
    if ($restoredLocation -ne $storedPath) { throw '恢复后的附件未回到原有受管文件。' }

    $retireInput = Join-Path $root '空间清理验收.txt'
    Set-Content -LiteralPath $retireInput -Value '独立的清理验收附件' -Encoding utf8NoBOM
    $retireAsset = (Invoke-ResearchCli @('attachment','add') @{paths=@($retireInput)}).data.data.results[0]
    $retirePath = (Invoke-ResearchCli @('attachment','location','--id',$retireAsset.id)).data.path
    $retireUsage = (Invoke-ResearchCli @('attachment','references','--id',$retireAsset.id)).data
    $retireDelete = (Invoke-ResearchCli @('attachment','delete','--id',$retireAsset.id) @{
        expect_revision=$retireAsset.revision;confirmed=$true;expect_workspace_revision=$retireUsage.workspace_revision;
        attachment_usage_token=$retireUsage.attachment_usage_token
    }).data.data.results[0].deleted_records[0]
    $protectedPreview = (Invoke-ResearchCli @('attachment','reclaim-preview')).data
    if ($protectedPreview.plan.files | Where-Object sha256 -eq $retireAsset.fields.sha256) {
        throw '空间清理错误地列出了回收站里的可恢复附件。'
    }
    $purgeAsset = (Invoke-ResearchCli @('history','trash-purge-preview','--batch-id',$retireDelete.delete_batch_id)).data
    $null = Invoke-ResearchCli @('history','trash-purge-apply','--batch-id',$retireDelete.delete_batch_id) @{
        expect_workspace_revision=$purgeAsset.workspace_revision;confirmation='永久清理'
    }
    $reclaimPreview = (Invoke-ResearchCli @('attachment','reclaim-preview')).data
    $reclaimCandidate = $reclaimPreview.plan.files | Where-Object sha256 -eq $retireAsset.fields.sha256
    if (!$reclaimCandidate -or $reclaimCandidate.size_bytes -ne (Get-Item -LiteralPath $retireInput).Length) {
        throw '无引用附件未被正确列入空间清理预览。'
    }
    $reclaimed = (Invoke-ResearchCli @('attachment','reclaim-apply') @{
        plan=$reclaimPreview.plan;selected=@($reclaimCandidate.sha256);confirmation='释放空间'
    }).data.data
    if ($reclaimed.reclaimed_files -ne 1 -or $reclaimed.reclaimed_bytes -ne $reclaimCandidate.size_bytes -or
        [IO.File]::Exists($retirePath) -or ![IO.File]::Exists($storedPath)) {
        throw '安装版附件空间清理结果与预览或共享保护不符。'
    }

    $nextVersion = Join-Path $root '共享附件新版本.csv'
    Set-Content -LiteralPath $nextVersion -Value @('名称,数量','合成数据,2') -Encoding utf8NoBOM
    $versionPreview = (Invoke-ResearchCli @('attachment','version-preview','--id',$storedId) @{path=$nextVersion}).data
    if ($versionPreview.attachment_usage.structured.Count -ne $usagePreview.attachment_usage.structured.Count -or
        $versionPreview.attachment_usage.markdown.Count -ne 1 -or
        $versionPreview.plan.incoming.extension -ne 'csv') {
        throw '安装版的新版本预览缺少共享关联、正文引用或文件类型。'
    }
    $versionResult = (Invoke-ResearchCli @('attachment','version-apply') @{
        path=$nextVersion;plan=$versionPreview.plan;confirmed=$true
    }).data
    $newStorage = (Invoke-ResearchCli @('attachment','location','--id',$storedId)).data.path
    $versionLink = (Invoke-ResearchCli @('relation','get','--id',$summaryLink)).data
    if ($versionResult.data.record.id -ne $storedId -or $newStorage -eq $storedPath -or
        [IO.File]::ReadAllText($newStorage) -ne [IO.File]::ReadAllText($nextVersion) -or
        ![IO.File]::Exists($storedPath) -or $versionLink.fields.display_name_override -ne '选题内的共享附件') {
        throw '安装版替换附件后的共享关联或字节校验失败。'
    }
    $undoVersion = (Invoke-ResearchCli @('history','preview-undo','--batch-id',$versionResult.operation_id)).data
    $null = Invoke-ResearchCli @('history','undo','--batch-id',$versionResult.operation_id) @{
        expect_workspace_revision=$undoVersion.workspace_revision;confirmed=$true
    }
    if ((Invoke-ResearchCli @('attachment','location','--id',$storedId)).data.path -ne $storedPath) {
        throw '安装版附件版本撤销未恢复原始路径。'
    }

    $homepage = (Invoke-ResearchCli @('workspace','home-activity') @{
        visited_ids=@($moveTarget,$summaryTopic,$otherDirection,$summaryTopic);limit=2
    }).data
    if ($homepage.visited.Count -ne 2 -or $homepage.visited[0].record.id -ne $summaryTopic -or
        $homepage.visited[0].path[-1] -ne '汇总验收选题' -or $homepage.visited[1].record.id -ne $otherDirection -or
        ($homepage.modified | Where-Object { $_.record.id -eq $moveTarget -or $_.record.source -eq 'builtin' })) {
        throw '安装版首页活动出现顺序、路径或生命周期错误。'
    }

    $questions = (Invoke-ResearchCli @('section','list','--scope-id',$otherDirection)).data.items |
        Where-Object { $_.fields.key -eq 'questions' } | Select-Object -First 1
    if (!$questions) { throw '安装版方向缺少关键问题板块。' }
    $null = Invoke-ResearchCli @('section','set-content') @{
        id=$questions.id;expect_revision=$questions.revision;expect_body_hash=$questions.body_hash;body='**安装验收问题**'
    }
    $overview = (Invoke-ResearchCli @('workspace','research-overview','--id',$otherDirection)).data
    if ($overview.topics -lt 1 -or $overview.attachments -lt 1 -or $overview.resources -lt 1 -or
        !($overview.summaries | Where-Object { $_.id -eq $questions.id -and $_.excerpt -eq '安装验收问题' })) {
        throw '安装版科研概览的资料统计或板块摘要错误。'
    }

    $schemaRepairResult = Test-InstalledSchemaRepair
    $backupRestoreResult = Test-InstalledBackupRestore $otherDirection $questions.id $storedId
    $topicImportResult = Test-InstalledTopicImport
    $historyRestoreResult = Test-InstalledHistoricalBodyRestore
    if ($CataloguePackage) {
        $catalogueJson = & (Join-Path $PSScriptRoot 'test-catalogue-zip.ps1') -Package $CataloguePackage `
            -Cli $cli -ExpectedRoots 7 -ExpectedBranches 374 -ExpectedDirections 2327
        $catalogueResult = ConvertFrom-Json -InputObject ($catalogueJson -join "`n")
        if ($catalogueResult.result -cne 'passed' -or $catalogueResult.nodes_created -ne 2701 -or
            $catalogueResult.topics -ne 0 -or $catalogueResult.sections -ne 0 -or $catalogueResult.content_files -ne 0) {
            throw '真实目录 ZIP 的导入结果不符合验收要求。'
        }
    }

    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--proxy-server=http://127.0.0.1:9 --disable-quic'
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $root 'webview-test-profile'
    $null = New-Item -ItemType Directory -Path $applicationProfile
    $env:RESEARCHATLAS_APP_CONFIG_DIR = $applicationProfile
    $lastWorkspace = Join-Path $applicationProfile 'last-workspace.json'
    $recentWorkspaces = Join-Path $applicationProfile 'recent-workspaces.json'
    ConvertTo-Json -InputObject @{path=$workspace;name='仅供启动定位'} -Compress |
        Set-Content -LiteralPath $lastWorkspace -Encoding utf8NoBOM
    $desktopProcess = Start-Process -FilePath $gui -WorkingDirectory $root -WindowStyle Hidden -PassThru
    $webview = $null
    $webviewChildren = @()
    $webviewProxyVerified = $false
    $opened = $null
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
        if ($desktopProcess.HasExited) { throw '桌面程序在初始化期间退出。' }
        if (!$webview) {
            $webviewChildren = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($desktopProcess.Id) AND Name='msedgewebview2.exe'")
            $configured = $webviewChildren | Where-Object {
                $_.CommandLine -and
                    $_.CommandLine.Contains($env:WEBVIEW2_USER_DATA_FOLDER, [StringComparison]::OrdinalIgnoreCase) -and
                    $_.CommandLine.Contains('--proxy-server=http://127.0.0.1:9')
            } | Select-Object -First 1
            if ($configured) {
                $webview = $configured
                $webviewProxyVerified = $true
            } elseif ($AllowRunnerWebViewProxy -and (Test-Path -LiteralPath $env:WEBVIEW2_USER_DATA_FOLDER -PathType Container)) {
                $webview = $webviewChildren | Select-Object -First 1
            }
        }
        $last = Get-Content -LiteralPath $lastWorkspace -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($last.name -eq 'Windows 安装验收') { $opened = $last }
        if ($webview -and $opened) { break }
        Start-Sleep -Milliseconds 500
    }
    if (!$webview) {
        throw "未检测到同时使用验收配置目录和指定代理的 WebView2。桌面进程的 WebView2 子进程数：$($webviewChildren.Count)。"
    }
    if (!$webviewProxyVerified) {
        Write-Warning '本次仅确认隔离的 WebView2 启动和工作区打开。托管环境中的指定代理未获得验证。'
    }
    if (!$opened -or ($opened.path -replace '^\\\\\?\\', '') -ine $workspace -or
        $opened.workspace_id -ne $created.workspace_id) {
        throw '桌面启动后登记的工作区与测试工作区不一致。'
    }
    if (Test-Path -LiteralPath $recentWorkspaces) { throw '自动打开工作区后重新添加了最近工作区记录。' }

    $hashBefore = (Get-FileHash -LiteralPath (Join-Path $workspace 'workspace.json')).Hash
    $dbBefore = (Get-FileHash -LiteralPath (Join-Path $workspace 'data\workspace.sqlite')).Hash
} finally {
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $previousWebView
    $env:WEBVIEW2_USER_DATA_FOLDER = $previousWebViewProfile
    $env:RESEARCHATLAS_APP_CONFIG_DIR = $previousApplicationProfile
    $OutputEncoding = $previousEncoding
    [Console]::OutputEncoding = $previousConsoleEncoding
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
if ((Get-FileHash -LiteralPath $Installer -Algorithm SHA256).Hash -ne $installerSha256) {
    throw '安装包在验收期间发生变化。'
}
$cli = $postUninstallCli
$reopened = Invoke-ResearchCli @('workspace','info')
if ($reopened.workspace_id -ne $created.workspace_id) { throw '卸载后无法读取原工作区身份。' }
[pscustomobject]@{
    InstallerBytes = $installerBytes
    InstallerSha256 = $installerSha256
    InstalledCliSha256 = $installedCliSha256
    SchemaRepair = $schemaRepairResult
    BackupRestore = $backupRestoreResult
    TopicImport = $topicImportResult
    HistoricalBodyRestore = $historyRestoreResult
    CatalogueImport = $catalogueResult
    Workspace = $workspace
    WorkspaceId = $created.workspace_id
    VerifiedScore = $evaluation.data.score
    HtmlReportVerified = $true
    SplitMarkdownVerified = $true
    BibliographyVerified = $true
    EvaluationChartsVerified = $true
    TreeMoveVerified = $true
    SearchFiltersVerified = $true
    ImportHistoryVerified = $true
    UpdatePresetVerified = $true
    HistoryExportVerified = $true
    RestoreLocationVerified = $true
    AttachmentBatchVerified = $true
    FolderDispositionVerified = $true
    MaterialSummaryVerified = $true
    AttachmentMetadataAndLocationVerified = $true
    ResourceDetailsVerified = $true
    AttachmentUsageVerified = $true
    AssetReclamationVerified = $true
    AttachmentVersionVerified = $true
    HomeActivityVerified = $true
    ResearchOverviewVerified = $true
    WebView2Started = $true
    WebView2ProxyVerified = $webviewProxyVerified
    DesktopOpenedTestWorkspace = $true
    StartupPreservedRecentList = $true
    CrossProcessLockVerified = $true
    UninstallPreservedWorkspace = $true
} | ConvertTo-Json -Depth 6 -Compress

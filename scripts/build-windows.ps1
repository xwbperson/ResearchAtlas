param(
    [ValidateSet('release', 'debug')]
    [string]$Configuration = 'release',
    [switch]$LockedOffline
)

$ErrorActionPreference = 'Stop'
$projectDirectory = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$desktopDirectory = Join-Path $projectDirectory 'apps\desktop'
$desktopHost = Join-Path $desktopDirectory 'src-tauri'
$cargoTool = Get-Command cargo.exe -ErrorAction SilentlyContinue
$cargoExecutable = if ($cargoTool) {
    $cargoTool.Source
} else {
    Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
}
if (-not (Test-Path -LiteralPath $cargoExecutable -PathType Leaf)) {
    throw '需要安装可供 Windows MSVC 使用的 Rust 和 Cargo。'
}
$targetTriple = 'x86_64-pc-windows-msvc'
$targetDirectory = if ($env:CARGO_TARGET_DIR) {
    [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR, $projectDirectory)
} else {
    Join-Path $projectDirectory 'target'
}
$cargoArguments = @('build', '--locked', '--package', 'research-cli', '--target', $targetTriple)
if ($Configuration -eq 'release') { $cargoArguments += '--release' }
if ($LockedOffline) { $cargoArguments += '--offline' }

Push-Location -LiteralPath $projectDirectory
try {
    & $cargoExecutable @cargoArguments
    if ($LASTEXITCODE -ne 0) { throw 'research-cli 构建失败。' }
} finally {
    Pop-Location
}

$bundleBinaries = Join-Path $desktopHost 'binaries'
New-Item -ItemType Directory -Path $bundleBinaries -Force | Out-Null
$cliBinary = Join-Path $targetDirectory "$targetTriple\$Configuration\research-cli.exe"
Copy-Item -LiteralPath $cliBinary -Destination (Join-Path $bundleBinaries "research-cli-$targetTriple.exe") -Force

$tauriArguments = @('run', 'tauri', '--', 'build', '--target', $targetTriple, '--config', 'src-tauri/bundle-windows.json', '--bundles', 'nsis')
if ($Configuration -eq 'debug') { $tauriArguments += '--debug' }
$tauriArguments += @('--', '--locked')
$processPath = $env:Path
$originalTarget = $env:CARGO_TARGET_DIR
$originalOffline = $env:CARGO_NET_OFFLINE
Push-Location -LiteralPath $desktopDirectory
try {
    $env:Path = "$(Split-Path -Parent $cargoExecutable);$processPath"
    $env:CARGO_TARGET_DIR = $targetDirectory
    if ($LockedOffline) { $env:CARGO_NET_OFFLINE = 'true' }
    & npm.cmd @tauriArguments
    if ($LASTEXITCODE -ne 0) { throw 'ResearchAtlas 的 Windows 安装包构建失败。' }
} finally {
    $env:Path = $processPath
    $env:CARGO_TARGET_DIR = $originalTarget
    $env:CARGO_NET_OFFLINE = $originalOffline
    Pop-Location
}

$version = (Get-Content -LiteralPath (Join-Path $desktopHost 'tauri.conf.json') -Raw | ConvertFrom-Json).version
$binaries = Join-Path $targetDirectory "$targetTriple\$Configuration"
$output = Join-Path $binaries 'bundle\nsis'
$installer = Join-Path $output "ResearchAtlas_${version}_x64-setup.exe"
if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) {
    throw "找不到安装包：$installer"
}

$portableName = "ResearchAtlas_${version}_x64-portable"
$portable = Join-Path $output "$portableName.zip"
$launcher = Join-Path $PSScriptRoot 'launch-portable.cmd'
$temporary = Join-Path $output ('.' + [guid]::NewGuid().ToString('N') + '.zip')
try {
    $archive = [IO.Compression.ZipFile]::Open($temporary, [IO.Compression.ZipArchiveMode]::Create)
    try {
        $files = @(
            (Join-Path $binaries 'research-atlas.exe')
            $cliBinary
            $launcher
        )
        foreach ($file in $files) {
            $name = [IO.Path]::GetFileName($file)
            $null = [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, $file, "$portableName/$name", [IO.Compression.CompressionLevel]::Optimal
            )
        }
        $entry = $archive.CreateEntry("$portableName/使用说明.txt")
        $writer = [IO.StreamWriter]::new($entry.Open(), [Text.UTF8Encoding]::new($true))
        try {
            $writer.WriteLine(@'
ResearchAtlas Windows x64 便携版

1. 解压整个文件夹到可写位置，双击 launch-portable.cmd。
2. Windows 需具备 Microsoft Edge WebView2 Runtime。若系统没有该运行库，可使用同版本安装包，安装包包含离线运行库。
3. 最近工作区、界面配置和 WebView2 配置保存在程序旁的 portable-data 目录。科研工作区存放在应用中选定的位置。若也要随便携版迁移，可将工作区建在解压目录下，迁移后首次手动打开工作区。
4. research-cli.exe 是独立命令行工具，可用 --help 查看命令。
'@)
        } finally {
            $writer.Dispose()
        }
    } finally {
        $archive.Dispose()
    }
    Move-Item -LiteralPath $temporary -Destination $portable -Force
} finally {
    if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary }
}

$checksums = foreach ($package in @($installer, $portable)) {
    $hash = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $([IO.Path]::GetFileName($package))"
}
$checksums | Set-Content -LiteralPath (Join-Path $output 'SHA256SUMS.txt') -Encoding ascii
Write-Host "Windows 安装版、便携版和 SHA-256 清单已写入 $output"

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

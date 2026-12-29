#Requires -Version 7.0
[CmdletBinding()]
param(
    [string] $Destination
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$nativeDir = $PSScriptRoot
$exeName = 'CodexPerformanceUsage.exe'
$version = (Get-Content -LiteralPath (Join-Path $nativeDir 'Cargo.toml') -Raw) -match '(?m)^version\s*=\s*"([0-9a-zA-Z.-]+)"'
if (-not $version) { throw 'Cargo.toml 版本读取失败' }
$version = $Matches[1]
$cargoExe = Join-Path $nativeDir 'target\release\codex-performance-usage.exe'
$readme = Join-Path $nativeDir 'README.zh.md'
$license = Join-Path (Split-Path -Parent $nativeDir) 'LICENSE'
$thirdParty = Join-Path $nativeDir 'THIRD-PARTY.txt'
$sysroot = & rustc --print sysroot
$rustNotice = Join-Path $sysroot 'share\doc\rust\COPYRIGHT-library.html'
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$before = $env:CARGO_ENCODED_RUSTFLAGS

if ([string]::IsNullOrWhiteSpace($Destination)) {
    $distRoot = Join-Path $nativeDir 'dist'
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
    $releaseDir = Join-Path $distRoot $stamp
    $suffix = 1
    while (Test-Path -LiteralPath $releaseDir) {
        $releaseDir = Join-Path $distRoot ("{0}-{1}" -f $stamp, $suffix)
        $suffix++
    }
}
else {
    $releaseDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
}

if (Test-Path -LiteralPath $releaseDir) {
    throw "发布目录已存在，为避免覆盖已有文件，请指定新的 -Destination：$releaseDir"
}

foreach ($required in @($readme, $license, $thirdParty, $rustNotice)) {
    if (-not (Test-Path -LiteralPath $required -PathType Leaf)) {
        throw "缺少打包所需文件：$required"
    }
}

Push-Location -LiteralPath $nativeDir
try {
    & cargo test --locked
    if ($LASTEXITCODE -ne 0) {
        throw "cargo test --locked 失败（退出码 $LASTEXITCODE）。"
    }

    # Remove absolute checkout and dependency paths from release panic messages.
    $flags = @("--remap-path-prefix=$cargoHome=cargo","--remap-path-prefix=$nativeDir=app","--remap-path-prefix=$sysroot=rust")
    if ($before) { $flags = @($before) + $flags }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    & cargo build --release --locked --target-dir (Join-Path $nativeDir target)
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release --locked 失败（退出码 $LASTEXITCODE）。"
    }
}
finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $before
    Pop-Location
}

if (-not (Test-Path -LiteralPath $cargoExe -PathType Leaf)) {
    throw "未找到 Cargo 发布产物：$cargoExe"
}

$null = New-Item -ItemType Directory -Path $releaseDir -Force

$copies = @(
    @{ Source = $cargoExe; Name = $exeName }
    @{ Source = $readme; Name = 'README.zh.md' }
    @{ Source = $license; Name = 'LICENSE' }
    @{ Source = $thirdParty; Name = 'THIRD-PARTY.txt' }
    @{ Source = $rustNotice; Name = 'RUST-NOTICES.html' }
)
foreach ($item in $copies) {
    Copy-Item -LiteralPath $item.Source -Destination (Join-Path $releaseDir $item.Name)
}

$zipName = "codex-performance-usage-$version-win-x64.zip"
$zipPath = Join-Path $releaseDir $zipName
$archiveFiles = @(
    (Join-Path $releaseDir $exeName)
    (Join-Path $releaseDir 'README.zh.md')
    (Join-Path $releaseDir 'LICENSE')
    (Join-Path $releaseDir 'THIRD-PARTY.txt')
    (Join-Path $releaseDir 'RUST-NOTICES.html')
)
Compress-Archive -LiteralPath $archiveFiles -DestinationPath $zipPath -CompressionLevel Optimal

$hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
$shaPath = Join-Path $releaseDir ($zipName + '.sha256')
Set-Content -LiteralPath $shaPath -Value ("{0}  {1}`n" -f $hash, $zipName) -Encoding ascii -NoNewline

Write-Host "发布目录: $releaseDir"
Write-Host "可执行文件: $(Join-Path $releaseDir $exeName)"
Write-Host "压缩包: $zipPath"
Write-Host "SHA256: $shaPath"
Write-Host "SHA256($zipName) = $hash"

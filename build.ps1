#requires -Version 7.2
param(
    [Parameter(Mandatory)][string]$Destination,
    [switch]$SelfContained,
    [string]$Proof,
    [string]$DotNet = 'dotnet'
)
$ErrorActionPreference = 'Stop'
$dest = [IO.Path]::GetFullPath($Destination)
$proofPath = if ($Proof) { [IO.Path]::GetFullPath($Proof) }
$projectDir = Join-Path $PSScriptRoot 'src/CodexPulse'
$project = Join-Path $projectDir 'CodexPulse.csproj'
$dotnetPath = (Get-Command $DotNet -CommandType Application -ErrorAction Stop).Source
$previousRuntime = $env:DOTNET_ROOT_X64
$previousGuiErrors = $env:DOTNET_DISABLE_GUI_ERRORS

if ((Test-Path -LiteralPath $dest) -and (Get-ChildItem -LiteralPath $dest -Force | Select-Object -First 1)) {
    throw 'Use an empty publish directory to avoid including old runtime files or personal settings.'
}

Push-Location $PSScriptRoot
try {
    & $dotnetPath publish $project -c Release -r win-x64 --self-contained $SelfContained.ToString().ToLowerInvariant() -o $dest
    if ($LASTEXITCODE) { throw 'Publish failed' }

    Copy-Item -LiteralPath "$PSScriptRoot/LICENSE", "$PSScriptRoot/README.md" -Destination $dest
    $licenses = New-Item -ItemType Directory -Path (Join-Path $dest 'licenses')
    Copy-Item -LiteralPath (Join-Path $projectDir 'tiktoken-LICENSE.txt') -Destination $licenses.FullName

    if ($SelfContained) {
        $assets = Get-Content -LiteralPath (Join-Path $projectDir 'obj/project.assets.json') -Raw | ConvertFrom-Json -AsHashtable
        $runtime = Get-Content -LiteralPath (Join-Path $dest 'CodexPerformanceUsage.runtimeconfig.json') -Raw | ConvertFrom-Json
        if (!$runtime.runtimeOptions.includedFrameworks) { throw 'Missing bundled frameworks' }
        foreach ($framework in $runtime.runtimeOptions.includedFrameworks) {
            $key = "$($framework.name).runtime.win-x64/$($framework.version)".ToLowerInvariant()
            $pack = $assets.packageFolders.Keys | ForEach-Object { Join-Path $_ $key } |
                Where-Object { Test-Path -LiteralPath $_ -PathType Container } | Select-Object -First 1
            if (!$pack) { throw "Runtime pack missing for $key" }

            $notices = Get-ChildItem -LiteralPath $pack -File | Where-Object Name -In 'LICENSE', 'LICENSE.TXT', 'THIRD-PARTY-NOTICES.TXT'
            if (!($notices.Name -match '^LICENSE')) { throw "License missing for $key" }
            foreach ($notice in $notices) {
                $name = "$($framework.name)-$($framework.version)-$($notice.BaseName).txt"
                Copy-Item -LiteralPath $notice.FullName -Destination (Join-Path $licenses.FullName $name)
            }
        }
    }
    else {
        $env:DOTNET_ROOT_X64 = Split-Path -Parent $dotnetPath
    }

    $env:DOTNET_DISABLE_GUI_ERRORS = '1'
    $app = Join-Path $dest 'CodexPerformanceUsage.exe'
    foreach ($test in '--self-test', '--mount-proof', '--follow-proof') {
        & $app $test | Out-Null
        if ($LASTEXITCODE) { throw "$test failed with exit code $LASTEXITCODE" }
        Write-Host "$test passed"
    }
    if ($proofPath) {
        & $app --proof $proofPath | Out-Null
        if ($LASTEXITCODE) { throw 'Layout checks failed' }
        Write-Host 'Layout checks passed'
    }
}
finally {
    $env:DOTNET_ROOT_X64 = $previousRuntime
    $env:DOTNET_DISABLE_GUI_ERRORS = $previousGuiErrors
    Pop-Location
}

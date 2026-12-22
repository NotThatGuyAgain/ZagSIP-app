param(
    [string]$Executable = (Join-Path $PSScriptRoot '../native/target/release/zagsip.exe'),
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '../artifacts/releases'),
    [string]$Compiler,
    [string]$RuntimeDirectory
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$version = (Get-Content -Raw (Join-Path $root 'package.json') | ConvertFrom-Json).version
$manifest = Get-Content -Raw (Join-Path $root 'native/Cargo.toml')
if ($version -notmatch '^\d+\.\d+\.\d+$' -or $manifest -notmatch "(?m)^version = `"$([regex]::Escape($version))`"`r?$") {
    throw 'package.json and native/Cargo.toml must have the same numeric release version.'
}
if (-not $Compiler) {
    $command = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($command) { $Compiler = $command.Source }
    else {
        $Compiler = @("${env:ProgramFiles(x86)}/Inno Setup 6/ISCC.exe", "$env:ProgramFiles/Inno Setup 6/ISCC.exe", "$env:LOCALAPPDATA/Programs/Inno Setup 6/ISCC.exe") |
            Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    }
}
if (-not $Compiler -or -not (Test-Path -LiteralPath $Compiler)) { throw 'Install Inno Setup 6, or pass -Compiler /path/to/ISCC.exe.' }
$output = [IO.Path]::GetFullPath($OutputDirectory)
$stage = Join-Path $root "artifacts/staging/windows-$([guid]::NewGuid().ToString('N'))"
& (Join-Path $PSScriptRoot 'package-native.ps1') -Executable $Executable -OutputDirectory $stage -RuntimeDirectory $RuntimeDirectory
New-Item -ItemType Directory -Force -Path $output | Out-Null
& $Compiler "/DAppVersion=$version" "/DPackageDirectory=$stage" "/DReleaseDirectory=$output" (Join-Path $root 'packaging/windows/zagsip.iss')
if ($LASTEXITCODE -ne 0) { throw "Installer compiler failed: $LASTEXITCODE" }
$zip = Join-Path $output "ZagSIP-$version-windows-x64-portable.zip"
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -Force
Get-ChildItem -LiteralPath $output -File | Where-Object Name -Like "ZagSIP-$version-windows-x64*" | ForEach-Object {
    if ($_.Extension -ne '.sha256') {
        $hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        [IO.File]::WriteAllText("$($_.FullName).sha256", "$hash  $($_.Name)`n")
    }
}
Write-Output "Release files: $output"

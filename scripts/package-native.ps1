param(
    [Parameter(Mandatory)][string]$Executable,
    [string]$Assets = (Join-Path $PSScriptRoot '../engine/local/embedded-assets'),
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '../artifacts/ZagSIP-windows-x64'),
    [string]$RuntimeDirectory
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
# Ship the redistributable CRT beside the app, so no developer tools or admin
# installation of the system-wide Visual C++ runtime is needed on the target PC.
if (-not $RuntimeDirectory) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    $visualStudio = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -ne 0 -or -not $visualStudio) { throw 'Visual Studio C++ redistributable files not found; supply -RuntimeDirectory.' }
    $RuntimeDirectory = Get-ChildItem -Path (Join-Path $visualStudio 'VC/Redist/MSVC/*/x64/Microsoft.VC*.CRT') -Directory |
        Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
}
foreach ($name in @('vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll')) {
    if (-not (Test-Path -LiteralPath (Join-Path $RuntimeDirectory $name))) { throw "Missing redistributable runtime: $name" }
}
$destination = [IO.Path]::GetFullPath($OutputDirectory)
# A package must start empty: never mix stale assets from an earlier build.
if ((Test-Path -LiteralPath $destination) -and (Get-ChildItem -LiteralPath $destination -Force | Select-Object -First 1)) {
    throw "Package directory must be empty: $destination"
}
New-Item -ItemType Directory -Force -Path $destination | Out-Null
Copy-Item -LiteralPath $Executable -Destination (Join-Path $destination 'zagsip.exe')
$engine = Join-Path $destination 'engine'
New-Item -ItemType Directory -Force -Path $engine | Out-Null
foreach ($name in @('BARESIP-LICENSE.txt','LIBRE-LICENSE.txt','OPENSSL-LICENSE.txt','ca-bundle.crt')) {
    Copy-Item -LiteralPath (Join-Path $Assets $name) -Destination $engine
}
Copy-Item -LiteralPath (Join-Path $Assets 'audio') -Destination $engine -Recurse -Force
$runtimeFiles = @(Get-ChildItem -LiteralPath $RuntimeDirectory -Filter '*.dll' -File)
foreach ($file in $runtimeFiles) { Copy-Item -LiteralPath $file.FullName -Destination $destination }
# Only the redistributable CRT DLLs may accompany the statically linked engine.
if (Get-ChildItem -LiteralPath $destination -Recurse -File | Where-Object {
    $_.Name -eq 'baresip.exe' -or ($_.Extension -eq '.dll' -and
        ($_.DirectoryName -ne $destination -or $_.Name -notin $runtimeFiles.Name))
}) {
    throw 'Package directory contains stale executable/DLL assets; choose a fresh output directory.'
}
Write-Output "Packaged embedded desktop: $destination"

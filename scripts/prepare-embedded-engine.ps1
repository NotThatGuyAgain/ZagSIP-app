param(
    [string]$SourceDirectory = (Join-Path $PSScriptRoot '../engine/local/baresip/sources'),
    [string]$AssetDirectory = (Join-Path $PSScriptRoot '../engine/local/embedded-assets'),
    [string]$OpenSSLRoot = $env:OPENSSL_ROOT_DIR
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $OpenSSLRoot) {
    $programFiles = if ($env:ProgramFiles) { $env:ProgramFiles } else { 'C:/Program Files' }
    $OpenSSLRoot = @('OpenSSL-Win64', 'OpenSSL') |
        ForEach-Object { Join-Path $programFiles $_ } |
        Where-Object { Test-Path -LiteralPath (Join-Path $_ 'include/openssl/ssl.h') -PathType Leaf } |
        Select-Object -First 1
    if (-not $OpenSSLRoot) { throw 'OpenSSL development installation not found. Install OpenSSL or set OPENSSL_ROOT_DIR.' }
}
$OpenSSLRoot = [IO.Path]::GetFullPath($OpenSSLRoot)
$sslLib = if ($env:OPENSSL_STATIC_LIB_DIR) { $env:OPENSSL_STATIC_LIB_DIR } else { Join-Path $OpenSSLRoot 'lib/VC/x64/MD' }
foreach ($required in @((Join-Path $OpenSSLRoot 'include/openssl/ssl.h'), (Join-Path $sslLib 'libssl_static.lib'), (Join-Path $sslLib 'libcrypto_static.lib'))) {
    if (-not (Test-Path -LiteralPath $required -PathType Leaf)) { throw "OpenSSL development file required: $required" }
}
$license = Get-ChildItem -LiteralPath $OpenSSLRoot -Filter '*LICENSE*' -File | Select-Object -First 1
if (-not $license) { throw 'OpenSSL license is required in the distribution.' }
function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed: $LASTEXITCODE" }
}
$sourceRoot = [IO.Path]::GetFullPath($SourceDirectory)
$assetRoot = [IO.Path]::GetFullPath($AssetDirectory)
New-Item -ItemType Directory -Force -Path $sourceRoot, $assetRoot | Out-Null
foreach ($entry in @(@('re', '65555dad439de9d6a81b3ee6092b9c096585249b'), @('baresip', '9cfab81550acc4bd38d6580d79b45cc6eea65cd6'))) {
    $source = Join-Path $sourceRoot $entry[0]
    if (-not (Test-Path -LiteralPath (Join-Path $source 'CMakeLists.txt'))) {
        Invoke-Checked 'git' @('clone', '--depth', '1', '--branch', 'v4.12.0', "https://github.com/baresip/$($entry[0]).git", $source)
    }
    $head = & git -C $source rev-parse HEAD
    if ($LASTEXITCODE -ne 0 -or $head -ne $entry[1]) { throw "Wrong $($entry[0]) source commit; expected $($entry[1]). Existing sources were preserved." }
}
$audio = Join-Path $assetRoot 'audio'
New-Item -ItemType Directory -Force -Path $audio | Out-Null
Get-ChildItem -LiteralPath (Join-Path $sourceRoot 'baresip/share') -Filter '*.wav' | Copy-Item -Destination $audio
Copy-Item -LiteralPath (Join-Path $sourceRoot 'baresip/LICENSE') -Destination (Join-Path $assetRoot 'BARESIP-LICENSE.txt')
Copy-Item -LiteralPath (Join-Path $sourceRoot 're/LICENSE') -Destination (Join-Path $assetRoot 'LIBRE-LICENSE.txt')
Copy-Item -LiteralPath $license.FullName -Destination (Join-Path $assetRoot 'OPENSSL-LICENSE.txt')
Invoke-WebRequest -Uri 'https://curl.se/ca/cacert.pem' -OutFile (Join-Path $assetRoot 'ca-bundle.crt')
$env:OPENSSL_ROOT_DIR = $OpenSSLRoot
if ($env:GITHUB_ENV) {
    Add-Content -LiteralPath $env:GITHUB_ENV -Value "OPENSSL_ROOT_DIR=$OpenSSLRoot" -Encoding utf8
}
Write-Output "OpenSSL: $OpenSSLRoot"
Write-Output "Sources: $sourceRoot"
Write-Output "Assets: $assetRoot"
Write-Output 'Set ZAGSIP_ENGINE_SOURCES to Sources before cargo build when using a shared source cache.'

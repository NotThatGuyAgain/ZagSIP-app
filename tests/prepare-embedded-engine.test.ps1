$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$prepare = Join-Path $PSScriptRoot '../scripts/prepare-embedded-engine.ps1'
$fixture = Join-Path ([IO.Path]::GetTempPath()) "zagsip-openssl-test-$([guid]::NewGuid())"
$savedEnvironment = @{}
foreach ($name in @('ProgramFiles', 'OPENSSL_ROOT_DIR', 'OPENSSL_STATIC_LIB_DIR', 'GITHUB_ENV')) {
    $savedEnvironment[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    $sources = Join-Path $fixture 'sources'
    foreach ($name in @('re', 'baresip')) {
        $source = Join-Path $sources $name
        New-Item -ItemType Directory -Force -Path $source | Out-Null
        Set-Content -LiteralPath (Join-Path $source 'CMakeLists.txt') -Value '# fixture'
        Set-Content -LiteralPath (Join-Path $source 'LICENSE') -Value "$name license"
    }
    New-Item -ItemType Directory -Path (Join-Path $sources 'baresip/share') | Out-Null
    Set-Content -LiteralPath (Join-Path $sources 'baresip/share/ring.wav') -Value 'audio'
    # Keep the source/network setup outside this regression's OpenSSL path boundary.
    function git {
        $global:LASTEXITCODE = 0
        if ((Split-Path $args[1] -Leaf) -eq 're') { return '65555dad439de9d6a81b3ee6092b9c096585249b' }
        return '9cfab81550acc4bd38d6580d79b45cc6eea65cd6'
    }
    function Invoke-WebRequest {
        param($Uri, $OutFile)
        Set-Content -LiteralPath $OutFile -Value 'fixture CA bundle'
    }
    $env:ProgramFiles = Join-Path $fixture 'Program Files'
    $env:OPENSSL_ROOT_DIR = $null
    $env:OPENSSL_STATIC_LIB_DIR = $null
    $env:GITHUB_ENV = Join-Path $fixture 'github-env'
    $ssl = Join-Path $env:ProgramFiles 'OpenSSL'
    New-Item -ItemType Directory -Force -Path (Join-Path $ssl 'include/openssl'), (Join-Path $ssl 'lib/VC/x64/MD') | Out-Null
    foreach ($file in @('include/openssl/ssl.h', 'lib/VC/x64/MD/libssl_static.lib', 'lib/VC/x64/MD/libcrypto_static.lib', 'LICENSE.txt')) {
        Set-Content -LiteralPath (Join-Path $ssl $file) -Value 'fixture OpenSSL'
    }
    $assets = Join-Path $fixture 'assets'
    $caFixture = Join-Path $fixture 'ca-fixture'
    Set-Content -LiteralPath $caFixture -Value 'fixture CA bundle'
    $caHash = (Get-FileHash -LiteralPath $caFixture -Algorithm SHA256).Hash
    & $prepare -SourceDirectory $sources -AssetDirectory $assets -CaBundleSha256 $caHash
    if ((Get-Content (Join-Path $assets 'OPENSSL-LICENSE.txt')) -ne 'fixture OpenSSL') { throw 'OpenSSL license was not packaged' }
    if ($env:OPENSSL_ROOT_DIR -ne $ssl) { throw 'Cargo did not receive the detected OpenSSL directory' }
    if ((Get-Content $env:GITHUB_ENV) -notcontains "OPENSSL_ROOT_DIR=$ssl") { throw 'Later Actions steps did not receive the OpenSSL directory' }
    Write-Output 'PASS: current installer layout is detected, packaged, and exported to Cargo/Actions'

    $legacy = Join-Path $env:ProgramFiles 'OpenSSL-Win64'
    Move-Item -LiteralPath $ssl -Destination $legacy
    $env:OPENSSL_ROOT_DIR = $null
    & $prepare -SourceDirectory $sources -AssetDirectory $assets -CaBundleSha256 $caHash
    if ($env:OPENSSL_ROOT_DIR -ne $legacy) { throw 'Legacy installer layout was not detected' }
    Write-Output 'PASS: legacy installer layout remains supported'

    $custom = Join-Path $fixture 'custom OpenSSL'
    Move-Item -LiteralPath $legacy -Destination $custom
    $env:OPENSSL_ROOT_DIR = $custom
    & $prepare -SourceDirectory $sources -AssetDirectory $assets -CaBundleSha256 $caHash
    if ($env:OPENSSL_ROOT_DIR -ne $custom) { throw 'Explicit OPENSSL_ROOT_DIR was ignored' }
    Write-Output 'PASS: custom OPENSSL_ROOT_DIR is respected'

    $bundle = Join-Path $assets 'ca-bundle.crt'
    Set-Content -LiteralPath $bundle -Value 'earlier verified bundle'
    $rejected = $false
    try { & $prepare -SourceDirectory $sources -AssetDirectory $assets }
    catch {
        if ($_.Exception.Message -notmatch 'pinned SHA-256') { throw }
        $rejected = $true
    }
    if (-not $rejected) { throw 'A CA bundle with the wrong hash was accepted' }
    if ((Get-Content $bundle) -ne 'earlier verified bundle') { throw 'A rejected CA bundle replaced the verified one' }
    if (Test-Path -LiteralPath (Join-Path $assets 'ca-bundle.download')) { throw 'A rejected CA bundle was left behind' }
    Write-Output 'PASS: a CA bundle that does not match the pinned hash is rejected'

    Remove-Item -LiteralPath (Join-Path $custom 'lib/VC/x64/MD/libcrypto_static.lib')
    $rejected = $false
    try { & $prepare -SourceDirectory $sources -AssetDirectory $assets -CaBundleSha256 $caHash }
    catch {
        if ($_.Exception.Message -notmatch 'libcrypto_static.lib') { throw }
        $rejected = $true
    }
    if (-not $rejected) { throw 'Missing static development library was accepted' }
    Write-Output 'PASS: incomplete development installation is rejected before build'
}
finally {
    foreach ($name in $savedEnvironment.Keys) {
        [Environment]::SetEnvironmentVariable($name, $savedEnvironment[$name], 'Process')
    }
    $resolvedFixture = [IO.Path]::GetFullPath($fixture)
    $temporaryRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
    if (-not $resolvedFixture.StartsWith($temporaryRoot, [StringComparison]::OrdinalIgnoreCase)) { throw 'Refusing to remove a fixture outside the temporary directory' }
    if (Test-Path -LiteralPath $resolvedFixture) { Remove-Item -LiteralPath $resolvedFixture -Recurse -Force }
}

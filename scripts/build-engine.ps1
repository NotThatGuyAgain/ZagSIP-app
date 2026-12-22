param([string]$OutputDirectory = (Join-Path $PSScriptRoot '../engine/local/baresip'))
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}

$outputRoot = [IO.Path]::GetFullPath($OutputDirectory)
$sourceRoot = Join-Path $outputRoot 'sources'
$reSource = Join-Path $sourceRoot 're'
$sipSource = Join-Path $sourceRoot 'baresip'
New-Item -ItemType Directory -Force -Path $outputRoot, $sourceRoot | Out-Null
foreach ($entry in @(@('re', $reSource), @('baresip', $sipSource))) {
    if (-not (Test-Path -LiteralPath (Join-Path $entry[1] 'CMakeLists.txt'))) {
        Invoke-Checked 'git' @('clone', '--depth', '1', '--branch', 'v4.12.0', "https://github.com/baresip/$($entry[0]).git", $entry[1])
    }
}
$sslRoot = @('C:/Program Files/OpenSSL-Win64', 'C:/Program Files/OpenSSL') | Where-Object { Test-Path -LiteralPath (Join-Path $_ 'include/openssl/ssl.h') } | Select-Object -First 1
if (-not $sslRoot) { throw 'Install OpenSSL x64 development files before building the native engine.' }
$reBuild = Join-Path $reSource 'build'
$sipBuild = Join-Path $sipSource 'build'
# Upstream MSVC builds otherwise ignore every CLI argument because getopt.h is absent.
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'native/getopt.h') -Destination (Join-Path $sipSource 'include/getopt.h')
$sipCmake = Join-Path $sipSource 'CMakeLists.txt'
$cliDefinition = 'target_compile_definitions(baresip_exe PRIVATE HAVE_GETOPT)'
if (-not ([IO.File]::ReadAllText($sipCmake).Contains($cliDefinition))) { Add-Content -LiteralPath $sipCmake -Value "`n$cliDefinition`n" }
Invoke-Checked 'cmake' @('-S', $reSource, '-B', $reBuild, '-G', 'Visual Studio 17 2022', '-A', 'x64', '-DLIBRE_BUILD_SHARED=OFF', '-DLIBRE_BUILD_STATIC=ON', '-DCMAKE_DISABLE_FIND_PACKAGE_ZLIB=ON', "-DOPENSSL_ROOT_DIR=$sslRoot")
Invoke-Checked 'cmake' @('--build', $reBuild, '--config', 'Release', '--target', 're', '--parallel', '1')
$modules = 'account;auconv;auresamp;ctrl_tcp;debug_cmd;g711;menu;netroam;stun;turn;ice;uuid;wasapi;aufile;ausine;echo;srtp'
Invoke-Checked 'cmake' @('-S', $sipSource, '-B', $sipBuild, '-G', 'Visual Studio 17 2022', '-A', 'x64', '-DSTATIC=ON', "-DMODULES=$modules", "-DRE_INCLUDE_DIR=$reSource/include", "-DRE_LIBRARY=$reBuild/Release/re-static.lib", "-Dre_DIR=$reSource/cmake", '-DCMAKE_DISABLE_FIND_PACKAGE_ZLIB=ON', "-DOPENSSL_ROOT_DIR=$sslRoot")
Invoke-Checked 'cmake' @('--build', $sipBuild, '--config', 'Release', '--target', 'baresip_exe', '--parallel', '1')
Copy-Item -LiteralPath (Join-Path $sipBuild 'Release/baresip.exe') -Destination $outputRoot
Get-ChildItem -LiteralPath (Join-Path $sslRoot 'bin') -Filter '*.dll' | Copy-Item -Destination $outputRoot
Copy-Item -LiteralPath (Join-Path $sipSource 'LICENSE') -Destination (Join-Path $outputRoot 'BARESIP-LICENSE.txt')
Copy-Item -LiteralPath (Join-Path $reSource 'LICENSE') -Destination (Join-Path $outputRoot 'LIBRE-LICENSE.txt')
New-Item -ItemType Directory -Force -Path (Join-Path $outputRoot 'audio') | Out-Null
Get-ChildItem -LiteralPath (Join-Path $sipSource 'share') -Filter '*.wav' | Copy-Item -Destination (Join-Path $outputRoot 'audio')
Invoke-WebRequest -Uri 'https://curl.se/ca/cacert.pem' -OutFile (Join-Path $outputRoot 'ca-bundle.crt')
Get-ChildItem -LiteralPath $sslRoot -Filter '*LICENSE*' -File | ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $outputRoot 'OPENSSL-LICENSE.txt') }
Write-Output "Native engine built at $outputRoot"

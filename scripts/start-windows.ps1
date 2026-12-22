param([string]$BuildDirectory = (Join-Path $PSScriptRoot '../artifacts/windows'))
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath($BuildDirectory)
$app = Join-Path $root 'zagsip.exe'
if (-not (Test-Path -LiteralPath $app)) { throw "Download the Windows desktop artifact into $root first." }
if (-not (Test-Path -LiteralPath (Join-Path $root 'engine/ca-bundle.crt'))) { throw "Extract the complete desktop package, including engine assets, into $root first." }
$application = Start-Process -FilePath $app -WorkingDirectory $root -WindowStyle Hidden -PassThru
Write-Output "ZagSIP started (PID $($application.Id)): $app"

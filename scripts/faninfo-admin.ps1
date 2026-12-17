# READ-ONLY fan/temperature dump. Start this in an ADMIN PowerShell (PawnIO needs elevation):
#   powershell -ExecutionPolicy Bypass -File scripts\faninfo-admin.ps1
# Writes app-test\faninfo.txt (text + JSON). Needs target-l\release\examples\faninfo.exe
# (cargo build --release --target-dir target-l -p prismglas-fan --examples) and the modules
# (scripts\get-pawnio-modules.ps1). Nothing is written to the hardware.
param([string]$Modules = '')
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$exe  = Join-Path $root 'target-l\release\examples\faninfo.exe'
$out  = Join-Path $root 'app-test\faninfo.txt'
if (-not (Test-Path -LiteralPath $exe)) { throw "Missing $exe - build it first." }
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $out) | Out-Null

$ErrorActionPreference = 'Continue' # native stderr must not abort the script
$extra = @()
if ($Modules) { $extra = @('--modules', $Modules) }

$lines = @("faninfo $(Get-Date -Format s)", '--- text ---')
$lines += (& $exe @extra 2>&1 | ForEach-Object { "$_" })
$lines += '--- json ---'
$lines += (& $exe --json @extra 2>&1 | ForEach-Object { "$_" })
$lines | Set-Content -LiteralPath $out -Encoding UTF8
Write-Host "Written: $out"

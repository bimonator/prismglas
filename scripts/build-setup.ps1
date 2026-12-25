# Builds Prismglas-Setup.exe (one file, everything inside) into dist\.
# -Battery: folder of the WirelessBattery fork (GPL-3.0). Its source is packed into the setup too, as the licence asks for.
param([string]$Battery = "$PSScriptRoot\..\..\..\local\wireless-battery-autohide")
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..").Path
$Battery = (Resolve-Path $Battery).Path
function Invoke-Cargo { & cargo @args; if ($LASTEXITCODE) { throw "cargo $args failed" } }

Push-Location $repo
try {
    # The finished programs would carry the folder names of this PC.
    $env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~"
    Invoke-Cargo build --release
    $rel = "$repo\target\release"; $pay = "$repo\target\payload"; $bat = "$pay\WirelessBattery"
    if (Test-Path $pay) { Remove-Item $pay -Recurse -Force }
    New-Item -ItemType Directory "$pay\pawnio-modules", $bat | Out-Null
    'glasleiste.exe', 'glasleiste_tap.dll', 'prismglas.exe', 'prismglas-fansvc.exe' | ForEach-Object { Copy-Item "$rel\$_" $pay }
    Copy-Item "$repo\third_party\pawnio-modules\*" "$pay\pawnio-modules"
    if (-not (Test-Path "$pay\pawnio-modules\LpcIO.bin")) { throw 'Run scripts\get-pawnio-modules.ps1 first.' }
    & "$PSScriptRoot\get-bundled.ps1"
    Copy-Item "$repo\third_party\openrgb-dl\OpenRGB_1.1_Windows_64.zip" "$pay\openrgb.zip"
    Copy-Item "$repo\third_party\pawnio\PawnIO_setup.exe" $pay
    New-Item -ItemType Directory "$pay\licenses" | Out-Null
    Copy-Item "$repo\assets\THIRD_PARTY.txt" "$pay\licenses"
    # Windows' own tar: the one of Git takes C: for a computer name.
    & "$env:SystemRoot\System32\tar.exe" -xf "$repo\third_party\sources\OpenRGB-1.1-source.tar.gz" -C "$pay\licenses" --strip-components 1 openrgb/LICENSE
    if ($LASTEXITCODE) { throw 'No licence text in the OpenRGB source' }
    Rename-Item "$pay\licenses\LICENSE" 'GPL-2.0.txt'
    $exe = "$Battery\out-glasleiste3\WirelessBattery.exe"
    $newest = Get-ChildItem "$Battery\src", "$Battery\res" -Recurse -File | Sort-Object LastWriteTime | Select-Object -Last 1
    if ((Get-Item $exe).LastWriteTime -lt $newest.LastWriteTime) { throw "$exe is older than $($newest.Name): run make in $Battery first." }
    Copy-Item $exe $bat
    Copy-Item "$env:LOCALAPPDATA\Programs\WirelessBattery\headsetcontrol.exe" $bat
    $hash = (Get-FileHash "$bat\headsetcontrol.exe" -Algorithm SHA256).Hash
    if ($hash -ne 'e371da043710ddb8fc70af77f2ccad1cd03f8c6f49ba423e08764ad7a94a3c40') { throw "headsetcontrol.exe: unexpected SHA256 $hash" }
    Copy-Item "$Battery\LICENSE" "$bat\LICENSE.txt"
    Copy-Item "$Battery\installer\THIRD_PARTY_NOTICES.txt" $bat
    Compress-Archive -Path "$Battery\src", "$Battery\res", "$Battery\tests", "$Battery\Makefile", "$Battery\README.md", "$Battery\LICENSE" -DestinationPath "$bat\WirelessBattery-source.zip"

    $env:PRISMGLAS_PAYLOAD = $pay
    Push-Location "$repo\prismglas-setup"
    try { Invoke-Cargo build --release --target-dir "$repo\target-setup" } finally { Pop-Location }
    New-Item -ItemType Directory -Force "$repo\dist" | Out-Null
    Copy-Item "$repo\target-setup\release\prismglas-setup.exe" "$repo\dist\Prismglas-Setup.exe" -Force
    Copy-Item "$repo\third_party\sources\*.tar.gz" "$repo\dist" -Force
    Get-Item "$repo\dist\Prismglas-Setup.exe" | Select-Object FullName, Length
} finally { Pop-Location }

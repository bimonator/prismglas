# Downloads OpenRGB 1.1 (Windows 64-bit), verifies SHA256 and unpacks it to %LOCALAPPDATA%\prismglas\openrgb
# (OpenRGB.exe directly inside that folder). Aborts on a wrong hash. Usage: powershell -File scripts\get-openrgb.ps1
$ErrorActionPreference = 'Stop'

$url  = 'https://codeberg.org/OpenRGB/OpenRGB/releases/download/release_1.1/OpenRGB_1.1_Windows_64_8e16de2.zip'
$sha  = '63291726c6fc84eb479ef2ee752e97e1187f6ce9c49fd27eee40ded588a8172a'
$dest = Join-Path $env:LOCALAPPDATA 'prismglas\openrgb'
$work = Join-Path ([IO.Path]::GetTempPath()) ('get-openrgb-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null

try {
    $zip = Join-Path $work 'openrgb.zip'
    Write-Host "Downloading $url"
    Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing

    $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
    if ($got -ne $sha) { throw "SHA256 mismatch: expected $sha, got $got. Nothing was installed." }
    Write-Host 'SHA256 ok'

    $x = Join-Path $work 'x'
    Expand-Archive -LiteralPath $zip -DestinationPath $x
    # The archive holds one folder ("OpenRGB Windows 64-bit"); use the folder that contains OpenRGB.exe.
    $exe = Get-ChildItem -LiteralPath $x -Recurse -Filter 'OpenRGB.exe' | Select-Object -First 1
    if (-not $exe) { throw 'OpenRGB.exe not found in the archive.' }

    New-Item -ItemType Directory -Force -Path $dest | Out-Null
    Copy-Item -Path (Join-Path $exe.DirectoryName '*') -Destination $dest -Recurse -Force
    Write-Host "OpenRGB installed to $dest"
}
finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

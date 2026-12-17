# Downloads PawnIO.Modules 0.2.12 (LGPL-2.1), verifies SHA256 and unpacks ONLY LpcIO.bin, IntelMSR.bin and COPYING
# to %LOCALAPPDATA%\prismglas\pawnio-modules. Aborts on a wrong hash. The PawnIO driver itself is NOT installed
# by this script (install it yourself, as admin). Usage: powershell -File scripts\get-pawnio-modules.ps1
$ErrorActionPreference = 'Stop'

$url  = 'https://github.com/namazso/PawnIO.Modules/releases/download/0.2.12/release_0_2_12.zip'
$sha  = '09698897ce19b92f1043a2e322cfcf0b1fe823e0b576971b178a65244fb0af9d'
$want = @('LpcIO.bin', 'IntelMSR.bin', 'COPYING')
$dest = Join-Path $env:LOCALAPPDATA 'prismglas\pawnio-modules'
$work = Join-Path ([IO.Path]::GetTempPath()) ('get-pawnio-modules-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null

try {
    $zip = Join-Path $work 'modules.zip'
    Write-Host "Downloading $url"
    Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing

    $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
    if ($got -ne $sha) { throw "SHA256 mismatch: expected $sha, got $got. Nothing was installed." }
    Write-Host 'SHA256 ok'

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        foreach ($name in $want) {
            $entry = $archive.Entries | Where-Object { $_.Name -eq $name } | Select-Object -First 1
            if (-not $entry) { throw "$name not found in the archive." }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $dest $name), $true)
        }
    }
    finally { $archive.Dispose() }
    Write-Host "Modules installed to $dest"
}
finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

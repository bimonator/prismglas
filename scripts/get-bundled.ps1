# Downloads what build-setup.ps1 packs into the setup into third_party\: OpenRGB, the PawnIO installer (both pinned by SHA256) and
# the source code of OpenRGB and the PawnIO modules, which the licences ask to publish next to the setup (release.ps1 uploads it).
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$to = (Resolve-Path "$PSScriptRoot\..").Path + '\third_party'
$files = @(
    @('openrgb-dl\OpenRGB_1.1_Windows_64.zip', 'https://codeberg.org/OpenRGB/OpenRGB/releases/download/release_1.1/OpenRGB_1.1_Windows_64_8e16de2.zip', '63291726c6fc84eb479ef2ee752e97e1187f6ce9c49fd27eee40ded588a8172a'),
    @('pawnio\PawnIO_setup.exe', 'https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe', '1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032'),
    # Archives made on request: their bytes may change, so no hash. Never run, only passed on.
    @('sources\OpenRGB-1.1-source.tar.gz', 'https://codeberg.org/OpenRGB/OpenRGB/archive/release_1.1.tar.gz', $null),
    @('sources\PawnIO-2.2.0-source.tar.gz', 'https://github.com/namazso/PawnIO/archive/refs/tags/2.2.0.tar.gz', $null),
    @('sources\PawnIO.Modules-0.2.12-source.tar.gz', 'https://github.com/namazso/PawnIO.Modules/archive/refs/tags/0.2.12.tar.gz', $null)
)
foreach ($f in $files) {
    $path = Join-Path $to $f[0]
    New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
    if (-not (Test-Path $path)) { Invoke-WebRequest $f[1] -OutFile "$path.part" -UseBasicParsing; Move-Item "$path.part" $path }
    if ($f[2] -and (Get-FileHash $path -Algorithm SHA256).Hash -ne $f[2]) { Remove-Item $path; throw "$($f[0]): wrong SHA256, deleted" }
    "$($f[0]) ok"
}

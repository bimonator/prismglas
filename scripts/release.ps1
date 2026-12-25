# Publishes a new version: every installed Prismglas then offers it under "Install update".
#   1. raise `version` in prismglas-app\Cargo.toml and prismglas-setup\Cargo.toml, commit and push
#   2. scripts\release.ps1 -Notes "What is new"
# A commit alone changes nothing for the users, only a release does. Needs the GitHub CLI (gh), signed in.
param([Parameter(Mandatory)][string]$Notes)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..").Path
function Get-Version([string]$crate) { [regex]::Match((Get-Content "$repo\$crate\Cargo.toml" -Raw), '(?m)^version = "([\d.]+)"').Groups[1].Value }

$version = Get-Version prismglas-app
if ($version -ne (Get-Version prismglas-setup)) { throw 'prismglas-app and prismglas-setup have different versions.' }
Push-Location $repo
try {
    if (git status --porcelain) { throw 'There are uncommitted changes.' }
    git fetch --quiet
    if ((git rev-parse HEAD) -ne (git rev-parse '@{u}')) { throw 'Push first: the release must point to a commit on GitHub.' }
    if (git ls-remote --tags origin "v$version") { throw "v$version is already released, raise the version." }
    & "$PSScriptRoot\build-setup.ps1"
    gh release create "v$version" "$repo\dist\Prismglas-Setup.exe" (Get-ChildItem "$repo\dist\*-source.tar.gz").FullName --target (git rev-parse HEAD) --title "Prismglas $version" --notes $Notes
    if ($LASTEXITCODE) { throw 'gh release create failed' }
} finally { Pop-Location }

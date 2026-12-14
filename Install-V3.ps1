# Saves GameShelf version 3 (from .\out\v3, built by rust\build.ps1) next to the installed versions, without
# switching to it: the version in use stays as it is. Try version 3 from Main menu > Settings > Versions (or the
# "GameShelf - Switch version" shortcut), and switch back the same way any time.
#   -Use   switch to version 3 right away as well
param([switch]$Use)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$prog = Join-Path $env:LOCALAPPDATA 'Programs\GameShelf'
$src  = Join-Path $here 'out\v3\GameShelf.exe'
if (-not (Test-Path $src)) { throw "Build version 3 first: rust\build.ps1 (missing $src)" }
if (-not (Test-Path (Join-Path $prog 'GameShelf.exe'))) { throw "GameShelf isn't installed yet: run install.ps1 first" }

$v3 = Join-Path $prog 'versions\3'
New-Item -ItemType Directory -Force $v3 | Out-Null
Copy-Item $src (Join-Path $v3 'GameShelf.exe') -Force
Copy-Item (Join-Path $here 'Switch-GameShelfVersion.ps1') (Join-Path $prog 'Switch-GameShelfVersion.ps1') -Force

$inUse = if (Test-Path (Join-Path $prog 'version.txt')) { (Get-Content (Join-Path $prog 'version.txt') -Raw).Trim() } else { '1' }
$saved = (Get-ChildItem (Join-Path $prog 'versions') -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'GameShelf.exe') } | ForEach-Object Name | Sort-Object) -join ', '
"Version 3 saved: " + (Test-Path (Join-Path $v3 'GameShelf.exe')) + "  (" + [math]::Round((Get-Item (Join-Path $v3 'GameShelf.exe')).Length / 1MB, 1) + " MB)"
"Saved versions: $saved   In use: $inUse"
if ($Use) {
    & (Join-Path $prog 'Switch-GameShelfVersion.ps1') -Version 3 -Open
}

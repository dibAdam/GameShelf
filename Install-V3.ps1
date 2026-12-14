# Installs the GameShelf built by rust\build.ps1 (.\out\v3\GameShelf.exe) for the signed-in user, the same way a
# downloaded GameShelf.exe installs itself: %LOCALAPPDATA%\Programs\GameShelf, a Start menu shortcut and an
# "Installed apps" entry. A running GameShelf keeps going; the new build opens the next time GameShelf starts.
# (Publishing to everyone is different: raise VERSION and push, see README.md.)
$ErrorActionPreference = 'Stop'
$src = Join-Path $PSScriptRoot 'out\v3\GameShelf.exe'
if (-not (Test-Path $src)) { throw "Build it first: rust\build.ps1 (missing $src)" }
$p = Start-Process $src -ArgumentList '--install-self' -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "Installing failed: see $env:LOCALAPPDATA\GameShelf\error.log" }
"Installed GameShelf " + (Get-Content (Join-Path $env:LOCALAPPDATA 'Programs\GameShelf\version.txt') -Raw).Trim()

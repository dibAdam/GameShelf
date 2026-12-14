# Builds GameShelf version 3 (Rust) and puts GameShelf.exe in ..\out\v3.
# Needs Rust (MSVC toolchain). The build folder is kept short because the MSVC linker fails on long paths.
param([string]$Target = (Join-Path $env:TEMP 'gs-target'))
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$env:CARGO_TARGET_DIR = $Target
Push-Location $here
try {
    cargo build --release -p gameshelf
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
} finally { Pop-Location }
$dest = Join-Path $here '..\out\v3'
New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item (Join-Path $Target 'release\GameShelf.exe') (Join-Path $dest 'GameShelf.exe') -Force
"Built: " + (Resolve-Path (Join-Path $dest 'GameShelf.exe'))

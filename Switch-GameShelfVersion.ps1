# Switches GameShelf to another saved version (for example back to version 1 if version 2 misbehaves).
#   Switch-GameShelfVersion.ps1               -> lists the versions and asks which one
#   Switch-GameShelfVersion.ps1 -Version 1    -> goes straight to version 1
# Your library, play time, artwork and save backups are kept. Windows settings that a newer version changed
# (graphics card choices, power mode) are put back before going to an older version.
param([int]$Version = 0, [switch]$Open)
$ErrorActionPreference = 'Stop'
$prog = $PSScriptRoot
$data = Join-Path $env:LOCALAPPDATA 'GameShelf'
$exe  = Join-Path $prog 'GameShelf.exe'
$verFile = Join-Path $prog 'version.txt'
$log = @("Switch started " + (Get-Date))

function Get-Current { if (Test-Path $verFile) { [int](Get-Content $verFile -Raw).Trim() } else { 1 } }
$saved = @(Get-ChildItem (Join-Path $prog 'versions') -Directory -ErrorAction SilentlyContinue |
           Where-Object { $_.Name -match '^\d+$' -and (Test-Path (Join-Path $_.FullName 'GameShelf.exe')) } |
           ForEach-Object { [int]$_.Name } | Sort-Object -Descending)
$current = Get-Current

if ($Version -eq 0) {
    Write-Host ""
    Write-Host "GameShelf versions" -ForegroundColor Cyan
    foreach ($v in $saved) { if ($v -eq $current) { Write-Host "  $v   (in use now)" } else { Write-Host "  $v" } }
    Write-Host ""
    $answer = Read-Host "Type the version to switch to (or just press Enter to cancel)"
    if (-not $answer) { return }
    $Version = [int]$answer
    $Open = $true
}

$target = Join-Path $prog ("versions\" + $Version + "\GameShelf.exe")
if (-not (Test-Path $target)) { Write-Host "Version $Version isn't saved on this PC." -ForegroundColor Red; Start-Sleep 3; exit 1 }
if ($Version -eq $current -and (Test-Path $exe)) { Write-Host "Version $Version is already in use."; if ($Open) { Start-Process $exe }; exit 0 }
$log += "From version $current to version $Version"

# 1. Going back: undo what the newer version changed in Windows (version 2+ writes every change down).
if ($Version -lt $current -and (Test-Path $exe)) {
    try {
        $p = Start-Process $exe -ArgumentList '--undo-system-changes' -PassThru -WindowStyle Hidden
        if (-not $p.WaitForExit(30000)) { try { $p.Kill() } catch { } }
        $r = Join-Path $data 'undo-result.txt'
        if (Test-Path $r) { $log += "Undo: " + (Get-Content $r -Raw).Trim() }
    } catch { $log += "Undo failed: $_" }
}

# 2. Close GameShelf (the window and the background helper). A watcher waiting for a running game is left alone,
#    so the controller still switches back when that game closes.
$procs = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'GameShelf%'" -ErrorAction SilentlyContinue |
           Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($prog, [StringComparison]::OrdinalIgnoreCase) -and $_.CommandLine -notlike '*--watch*' -and $_.CommandLine -notlike '*--undo-system-changes*' })
$hadHelper = @($procs | Where-Object { $_.CommandLine -like '*--background*' -or $_.CommandLine -like '*--startup*' }).Count -gt 0
$hadWindow = @($procs | Where-Object { $_.CommandLine -notlike '*--background*' -and $_.CommandLine -notlike '*--startup*' }).Count -gt 0
foreach ($p in $procs) { try { Stop-Process -Id $p.ProcessId -Force } catch { } }
Start-Sleep -Milliseconds 800

# 3. Swap the program file (a file still in use can be renamed out of the way, not overwritten).
Get-ChildItem $prog -Filter 'GameShelf.exe.old*' -ErrorAction SilentlyContinue | ForEach-Object { try { Remove-Item $_.FullName -Force } catch { } }
if (Test-Path $exe) { Rename-Item $exe ("GameShelf.exe.old" + [DateTime]::Now.Ticks) }
Copy-Item $target $exe -Force
Set-Content $verFile $Version -Encoding ASCII
$log += "GameShelf.exe is now version $Version"

# 4. Older versions don't play trailers: free the space their previews used.
if ($Version -lt 2) {
    $tr = Join-Path $data 'trailers'
    if (Test-Path $tr) { try { Remove-Item $tr -Recurse -Force; $log += "Trailer previews removed" } catch { } }
}

# 5. Start it again the way it was running.
if ($hadHelper) { Start-Process $exe -ArgumentList '--background'; $log += "Background helper restarted" }
if ($Open -or $hadWindow) { Start-Process $exe; $log += "GameShelf opened" }

$log | Set-Content (Join-Path $data 'version-switch.txt') -Encoding UTF8
Write-Host "GameShelf is now on version $Version." -ForegroundColor Green

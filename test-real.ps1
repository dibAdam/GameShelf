# Checks the installed GameShelf's settings plumbing without opening its window. Restores the library afterwards.
$exe  = Join-Path $env:LOCALAPPDATA 'Programs\GameShelf\GameShelf.exe'
$data = Join-Path $env:LOCALAPPDATA 'GameShelf'
$lib  = Join-Path $data 'library.json'
$out  = @()
Copy-Item $lib "$lib.testbackup" -Force
function Set-GS($n, $v) { $p = Start-Process $exe -ArgumentList '--set-setting', $n, $v -PassThru -Wait; $p.ExitCode }
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

# Start with Windows
Set-GS StartupMode Hidden | Out-Null
$out += "Startup=Hidden -> Run entry: " + (Get-ItemProperty $run -Name GameShelf -ErrorAction SilentlyContinue).GameShelf
Set-GS StartupMode Off | Out-Null
$out += "Startup=Off -> Run entry removed: " + ($null -eq (Get-ItemProperty $run -Name GameShelf -ErrorAction SilentlyContinue))

# Background helper with a test keyboard shortcut (Ctrl+Alt+F9); no controller shortcut so nothing pops up mid-game
Set-GS KeyShortcut 120 | Out-Null; Set-GS KeyMods 3 | Out-Null
Remove-Item (Join-Path $data 'shortcut-status.txt') -ErrorAction SilentlyContinue
$h = Start-Process $exe -ArgumentList '--background' -PassThru
Start-Sleep -Seconds 4
$h.Refresh()
$out += "Helper running: " + (-not $h.HasExited) + ("   memory: {0:N0} MB" -f ($h.PrivateMemorySize64 / 1MB))
$out += "Keyboard shortcut registered: " + (Get-Content (Join-Path $data 'shortcut-status.txt') -ErrorAction SilentlyContinue)
$h2 = Start-Process $exe -ArgumentList '--background' -PassThru; Start-Sleep -Seconds 2
$out += "Second helper refused to start (single copy): " + $h2.HasExited
Start-Sleep -Seconds 6; $h.Refresh()
$out += ("Helper CPU after 10 s: {0:N2} s total" -f $h.TotalProcessorTime.TotalSeconds)
Stop-Process -Id $h.Id -Force
if (-not $h2.HasExited) { Stop-Process -Id $h2.Id -Force }

Copy-Item "$lib.testbackup" $lib -Force; Remove-Item "$lib.testbackup"
Remove-Item (Join-Path $data 'shortcut-status.txt') -ErrorAction SilentlyContinue
$out += "Settings restored. Error log: " + $(if (Test-Path (Join-Path $data 'error.log')) { (Get-Content (Join-Path $data 'error.log') -Tail 5) -join ' | ' } else { 'none' })
$out | Set-Content (Join-Path $PSScriptRoot 'test-real.txt') -Encoding UTF8
$out

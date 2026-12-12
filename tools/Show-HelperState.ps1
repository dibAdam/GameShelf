# Read-only: shows the last errors GameShelf logged and whether the background helper should be running.
$data = Join-Path $env:LOCALAPPDATA 'GameShelf'
$err = Join-Path $data 'error.log'
"--- error.log (last 25 lines, modified " + (Get-Item $err -ErrorAction SilentlyContinue).LastWriteTime + ")"
if (Test-Path $err) { Get-Content $err -Tail 25 }
"--- settings"
$lib = Get-Content (Join-Path $data 'library.json') -Raw | ConvertFrom-Json
"RunInBackground=" + $lib.RunInBackground + "  StartWithWindows=" + $lib.StartWithWindows
"--- recent Application log entries for GameShelf"
Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = (Get-Date).AddHours(-3) } -ErrorAction SilentlyContinue |
  Where-Object { $_.Message -like '*GameShelf*' } | Select-Object -First 5 | ForEach-Object { $_.TimeCreated.ToString() + "  " + ($_.Message -split "`n" | Select-Object -First 6) -join ' | ' }

# Installs GameShelf (from .\out) for the signed-in user, plus the staged library and DS4Windows setup.
# Safe to run again: it only fills in what is missing and updates GameShelf.exe.
$ErrorActionPreference = 'Stop'
$here  = $PSScriptRoot
$prog  = Join-Path $env:LOCALAPPDATA 'Programs\GameShelf'
$data  = Join-Path $env:LOCALAPPDATA 'GameShelf'
$ds4   = Join-Path $env:LOCALAPPDATA 'Programs\DS4Windows'
$log   = @()

# 1. GameShelf itself. A running copy can't be overwritten, but it can be renamed out of the way.
#    Every version is also kept in versions\<n> so you can switch back (Switch-GameShelfVersion.ps1).
New-Item -ItemType Directory -Force $prog | Out-Null
# this script installs version 2 (the C# build in .\out); VERSION now holds version 3's number
$newVersion = 2
$verFile = Join-Path $prog 'version.txt'
$oldExe = Join-Path $prog 'GameShelf.exe'
if ((Test-Path $oldExe) -and -not (Test-Path $verFile)) {
    # installed before versions existed: that copy is version 1
    $v1 = Join-Path $prog 'versions\1'
    New-Item -ItemType Directory -Force $v1 | Out-Null
    if (-not (Test-Path (Join-Path $v1 'GameShelf.exe'))) { Copy-Item $oldExe (Join-Path $v1 'GameShelf.exe') }
    if (Test-Path (Join-Path $data 'library.json')) { Copy-Item (Join-Path $data 'library.json') (Join-Path $v1 'library-at-upgrade.json') -Force }
    $log += "Version 1 saved: " + (Test-Path (Join-Path $v1 'GameShelf.exe'))
}
$vn = Join-Path $prog ("versions\" + $newVersion)
New-Item -ItemType Directory -Force $vn | Out-Null
Copy-Item (Join-Path $here 'out\GameShelf.exe') (Join-Path $vn 'GameShelf.exe') -Force
Copy-Item (Join-Path $here 'Switch-GameShelfVersion.ps1') (Join-Path $prog 'Switch-GameShelfVersion.ps1') -Force
Get-ChildItem $prog -Filter 'GameShelf.exe.old*' -ErrorAction SilentlyContinue | ForEach-Object { try { Remove-Item $_.FullName -Force } catch { } }
$exe = Join-Path $prog 'GameShelf.exe'
if (Test-Path $exe) { Rename-Item $exe ("GameShelf.exe.old" + [DateTime]::Now.Ticks) }
Copy-Item (Join-Path $here 'out\GameShelf.exe') $exe -Force
Copy-Item (Join-Path $here 'out\app.ico') (Join-Path $prog 'app.ico') -Force
Set-Content $verFile $newVersion -Encoding ASCII
$log += "GameShelf installed: " + (Test-Path $exe) + "  version " + $newVersion + "  saved versions: " + ((Get-ChildItem (Join-Path $prog 'versions') -Directory | ForEach-Object Name) -join ', ')

# 2. Library and artwork (only the first time).
if (-not (Test-Path (Join-Path $data 'library.json')) -and (Test-Path (Join-Path $here 'stage\data\library.json'))) {
    robocopy (Join-Path $here 'stage\data') $data /E /NFL /NDL /NJH /NJS /NP | Out-Null
    $log += "Library copied"
}
$log += "Library present: " + (Test-Path (Join-Path $data 'library.json')) + "  artwork files: " + @(Get-ChildItem (Join-Path $data 'art') -File -ErrorAction SilentlyContinue).Count

# 3. DS4Windows with the Xbox / PS4 mode profiles (only if it isn't there yet).
if (-not (Test-Path (Join-Path $ds4 'DS4Windows.exe')) -and (Test-Path (Join-Path $here 'stage\DS4Windows\DS4Windows.exe'))) {
    robocopy (Join-Path $here 'stage\DS4Windows') $ds4 /E /NFL /NDL /NJH /NJS /NP | Out-Null
    $log += "DS4Windows copied"
}
$log += "DS4Windows present: " + (Test-Path (Join-Path $ds4 'DS4Windows.exe')) + "  PS4 profile: " + (Test-Path (Join-Path $ds4 'Profiles\PS4Mode.xml'))

# 4. Shortcuts.
$ws = New-Object -ComObject WScript.Shell
foreach ($dir in @([Environment]::GetFolderPath('Desktop'), (Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'))) {
    $s = $ws.CreateShortcut((Join-Path $dir 'GameShelf.lnk'))
    $s.TargetPath = $exe; $s.WorkingDirectory = $prog; $s.IconLocation = "$exe,0"; $s.Description = 'Launch your games'; $s.Save()
}
$sw = $ws.CreateShortcut((Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\GameShelf - Switch version.lnk'))
$sw.TargetPath = (Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe')
$sw.Arguments = '-NoProfile -ExecutionPolicy Bypass -File "' + (Join-Path $prog 'Switch-GameShelfVersion.ps1') + '"'
$sw.WorkingDirectory = $prog; $sw.IconLocation = "$exe,0"; $sw.Description = 'Go back to an earlier GameShelf version'; $sw.Save()
$log += "Switch-version shortcut in Start menu: " + (Test-Path $sw.FullName)
$startup = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Startup\DS4Windows.lnk'
$log += "DS4Windows starts with Windows: " + (Test-Path $startup) + " -> target exists: " + (Test-Path $ws.CreateShortcut($startup).TargetPath)

# 5. If a game is running right now, watch it so the controller goes back to Xbox mode when it closes.
$idFile = Join-Path $here 'stage\watch-id.txt'
if ((Test-Path $idFile) -and (Get-Process MilesMorales -ErrorAction SilentlyContinue)) {
    $id = [IO.File]::ReadAllText($idFile, [Text.Encoding]::UTF8).Trim()
    Start-Process $exe -ArgumentList '--watch', ('"' + $id + '"')
    $log += "Watching the running game"
}

# 6. A background helper started from the old copy would keep opening the old version: restart it on the new one.
$helpers = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'GameShelf%'" -ErrorAction SilentlyContinue | Where-Object { $_.CommandLine -like '*--background*' -or $_.CommandLine -like '*--startup*' })
foreach ($h in $helpers) { try { Stop-Process -Id $h.ProcessId -Force } catch { } }
if ($helpers.Count -gt 0) { Start-Process $exe -ArgumentList '--background'; $log += "Background helper restarted on the new version" }
$ui = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'GameShelf%'" -ErrorAction SilentlyContinue | Where-Object { $_.CommandLine -notlike '*--background*' -and $_.CommandLine -notlike '*--watch*' })
$log += "GameShelf windows still open on the old version: " + $ui.Count

$log | Set-Content (Join-Path $here 'install-log.txt') -Encoding UTF8
$log

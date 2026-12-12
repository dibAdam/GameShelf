$out = @()
$paths = @(
  "$PSScriptRoot\build.ps1",
  "$([Environment]::GetFolderPath('Desktop'))\GameShelf.lnk",
  "$env:USERPROFILE\Downloads\win-x64\DS4Windows.exe",
  "$env:USERPROFILE\Downloads\win-x64\Profiles.xml",
  "$env:APPDATA\DS4Windows",
  "$env:APPDATA\DS4Windows\Profiles.xml",
  "$env:APPDATA\DS4Windows\Profiles\PS4Mode.xml",
  "$env:APPDATA\DS4Windows\Profiles\MilesMorales.xml",
  "$env:LOCALAPPDATA\Programs"
)
foreach ($p in $paths) { $out += "{0}  {1}" -f (Test-Path $p), $p }
$out += "Run key: " + ((Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue | Out-String).Trim())
$out += "DS4Windows processes: " + ((Get-Process DS4Windows -ErrorAction SilentlyContinue | ForEach-Object { $_.Path }) -join '; ')
$out += "Startup lnk target: " + (New-Object -ComObject WScript.Shell).CreateShortcut("$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Startup\DS4Windows.lnk").TargetPath
$out | Set-Content "$PSScriptRoot\check-real.txt" -Encoding UTF8
$out

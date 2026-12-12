# Builds GameShelf with the C# compiler that ships with Windows (.NET Framework 4.8) and installs it
# into .\out (install.ps1 copies it into place). No SDK or downloads needed.
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$src  = Join-Path $here 'src'
$out  = Join-Path $here "out"
$ico  = Join-Path $here 'app.ico'
New-Item -ItemType Directory -Force $out | Out-Null

# ---- app icon (drawn once): gradient tile with three game "covers" on a shelf
if (-not (Test-Path $ico)) {
    Add-Type -AssemblyName System.Drawing
    $bmp = New-Object System.Drawing.Bitmap 256, 256
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.Clear([System.Drawing.Color]::Transparent)
    function New-RoundRect([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
        $p = New-Object System.Drawing.Drawing2D.GraphicsPath
        $d = $r * 2
        $p.AddArc($x, $y, $d, $d, 180, 90); $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
        $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90); $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
        $p.CloseFigure(); return $p
    }
    $bg = New-Object System.Drawing.Drawing2D.LinearGradientBrush (New-Object System.Drawing.Point 0, 0), (New-Object System.Drawing.Point 256, 256), ([System.Drawing.Color]::FromArgb(255, 108, 92, 231)), ([System.Drawing.Color]::FromArgb(255, 0, 186, 255))
    $g.FillPath($bg, (New-RoundRect 8 8 240 240 58))
    $white = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 255, 255, 255))
    $soft  = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(150, 255, 255, 255))
    $g.FillPath($soft,  (New-RoundRect 46 84 46 100 12))
    $g.FillPath($white, (New-RoundRect 102 60 54 132 14))
    $g.FillPath($soft,  (New-RoundRect 166 84 46 100 12))
    $g.FillPath($white, (New-RoundRect 40 202 176 12 6))
    $g.Dispose()
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $png = $ms.ToArray()
    $fs = [System.IO.File]::Create($ico)
    $bw = New-Object System.IO.BinaryWriter $fs
    $bw.Write([UInt16]0); $bw.Write([UInt16]1); $bw.Write([UInt16]1)
    $bw.Write([Byte]0); $bw.Write([Byte]0); $bw.Write([Byte]0); $bw.Write([Byte]0)
    $bw.Write([UInt16]1); $bw.Write([UInt16]32); $bw.Write([UInt32]$png.Length); $bw.Write([UInt32]22)
    $bw.Write($png)
    $bw.Close()
}

# ---- compile
Get-Process GameShelf -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$out*" } | Stop-Process -Force
Start-Sleep -Milliseconds 400
$fw  = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
$wpf = Join-Path $fw 'WPF'
$refs = @(
    "$wpf\PresentationFramework.dll", "$wpf\PresentationCore.dll", "$wpf\WindowsBase.dll",
    "$fw\System.Xaml.dll", "$fw\System.Web.Extensions.dll", "$fw\System.Windows.Forms.dll",
    "$fw\System.Drawing.dll", "$fw\System.Core.dll", "$fw\System.dll", "$fw\System.Xml.dll",
    "$fw\System.Management.dll", "$fw\System.IO.Compression.dll", "$fw\System.IO.Compression.FileSystem.dll"
) | ForEach-Object { "/reference:$_" }
$files = Get-ChildItem $src -Filter *.cs | ForEach-Object { $_.FullName }
& "$fw\csc.exe" /nologo /target:winexe /optimize+ /codepage:65001 /platform:anycpu "/out:$out\GameShelf.exe" "/win32icon:$ico" @refs @files
if ($LASTEXITCODE -ne 0) { throw "Build failed" }
Copy-Item $ico (Join-Path $out 'app.ico') -Force
Write-Output "Built: $out\GameShelf.exe"

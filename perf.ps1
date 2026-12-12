# Runs the scripted UI test and samples the process's GPU (3D engine) use alongside it.
param([string]$Out, [string]$Mode = 'perf')
$p = Start-Process (Join-Path $PSScriptRoot 'out\GameShelf.exe') -ArgumentList @('--snapshot', $Out, '--menu', $Mode) -PassThru
$samples = @()
while (-not $p.HasExited) {
    try {
        $c = Get-Counter -Counter ("\GPU Engine(pid_" + $p.Id + "_*engtype_3D)\Utilization Percentage") -SampleInterval 1 -MaxSamples 1 -ErrorAction Stop
        $samples += ($c.CounterSamples | Measure-Object CookedValue -Sum).Sum
    } catch { Start-Sleep -Milliseconds 500 }
}
Get-Content $Out
if ($samples.Count -gt 0) {
    $s = $samples | Select-Object -Skip 2
    "GPU 3D use during the run: avg {0:0.0}%  max {1:0.0}%  (samples: {2})" -f ($s | Measure-Object -Average).Average, ($s | Measure-Object -Maximum).Maximum, $s.Count
    "GPU per second: " + (($samples | ForEach-Object { '{0:0}' -f $_ }) -join ' ')
}


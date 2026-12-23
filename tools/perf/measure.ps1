# Mesure CPU/RAM d'un processus : measure.ps1 <pid> <secondes>
param([int]$ProcId, [int]$Seconds = 5)
$p = Get-Process -Id $ProcId -ErrorAction SilentlyContinue
if (-not $p) { Write-Output "absent"; exit 1 }
$t0 = $p.CPU
$ram = $p.WorkingSet64 / 1MB
Start-Sleep -Seconds $Seconds
$p.Refresh()
$t1 = $p.CPU
$cpu = ($t1 - $t0) / $Seconds * 100
Write-Output ("{0:N1} {1:N1}" -f $ram, $cpu)

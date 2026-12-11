# Clears what a previous development run left behind, before `npm run dev` / `npm run build` (package.json's
# predev and prebuild): WestPlay's own processes started from this checkout's target folder (they lock the files
# cargo is about to rewrite) and a Vite server of this checkout's UI still holding port 5173 (vite.config.ts asks
# for that port strictly). Nothing outside this checkout is touched: an installed WestPlay keeps running.

$ErrorActionPreference = 'Stop'

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = Join-Path $root 'target'
$ui = Join-Path $root 'ui'

function Test-Under([string] $path, [string] $folder) {
    if (-not $path) { return $false }
    return $path.StartsWith($folder.TrimEnd('\') + '\', [System.StringComparison]::OrdinalIgnoreCase)
}

$names = @('westplay.exe', 'westplay-host.exe', 'westplay-maps.exe', 'westplay-probe.exe')
$ours = Get-CimInstance Win32_Process | Where-Object { $names -contains $_.Name -and (Test-Under $_.ExecutablePath $target) }

# The Vite server on 5173, when it is this checkout's (node running from the ui folder).
$listeners = Get-NetTCPConnection -LocalPort 5173 -State Listen -ErrorAction SilentlyContinue
foreach ($listener in $listeners) {
    $process = Get-CimInstance Win32_Process -Filter "ProcessId = $($listener.OwningProcess)" -ErrorAction SilentlyContinue
    if ($process -and $process.Name -eq 'node.exe' -and $process.CommandLine -and
        $process.CommandLine.IndexOf($ui, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
        $ours = @($ours) + $process
    } elseif ($process) {
        Write-Warning "Port 5173 is held by $($process.Name) (pid $($process.ProcessId)), not this checkout's UI: left running."
    }
}

foreach ($process in $ours | Sort-Object ProcessId -Unique) {
    Write-Host "sweep: stopping $($process.Name) (pid $($process.ProcessId))"
    Stop-Process -Id $process.ProcessId -Force -ErrorAction SilentlyContinue
}

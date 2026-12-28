# Measures what Syncia's design needs to know about this laptop. About 10 minutes.
# Writes only to a new folder in %TEMP% and one in Ubuntu's home, and deletes both.
# Elsewhere it lists names and sizes and opens no file. Changes no setting, stops no program.
# Prints numbers and program names, no file names.
#   powershell -NoProfile -ExecutionPolicy Bypass -File measure.ps1 [-Root C:\Coding] [-Only sample] [-Minutes 30]
param([string]$Root = 'C:\Coding', [string[]]$Only = @(), [int]$Minutes = 1)
$ErrorActionPreference = 'Stop'
$Only = @($Only -split ',' | Where-Object { $_ })   # -File passes a list as one string

# CPU seconds and disk/network bytes per program between two readings. Needs no admin rights.
function Read-Programs {
    $r = @{}
    Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property Name, PercentProcessorTime, IOReadBytesPersec, IOWriteBytesPersec, IOOtherBytesPersec |
        Where-Object { $_.Name -notin '_Total', 'Idle' } | ForEach-Object {
            $n = $_.Name -replace '#\d+$'
            if (-not $r[$n]) { $r[$n] = @(0.0, 0.0, 0.0, 0.0) }
            $r[$n][0] += $_.PercentProcessorTime / 1e7
            $r[$n][1] += $_.IOReadBytesPersec; $r[$n][2] += $_.IOWriteBytesPersec; $r[$n][3] += $_.IOOtherBytesPersec
        }
    $r
}
function Read-Network {
    $t = @(0.0, 0.0)
    Get-CimInstance Win32_PerfRawData_Tcpip_NetworkInterface | ForEach-Object { $t[0] += $_.BytesReceivedPersec; $t[1] += $_.BytesSentPersec }
    $t
}
function Show-Usage($a, $b, $na, $nb, $s, $top) {
    $cores = [Environment]::ProcessorCount
    $rows = foreach ($k in $b.Keys) {
        if ($a[$k]) {
            [pscustomobject]@{ Program = $k; 'CPU % of one core' = [math]::Round(($b[$k][0] - $a[$k][0]) / $s * 100, 1)
                'Read MB/s' = [math]::Round(($b[$k][1] - $a[$k][1]) / $s / 1e6, 2); 'Write MB/s' = [math]::Round(($b[$k][2] - $a[$k][2]) / $s / 1e6, 2)
                'Other MB/s' = [math]::Round(($b[$k][3] - $a[$k][3]) / $s / 1e6, 2) }
        }
    }
    $watched = 'syncthing', 'MsMpEng', 'vmmemWSL', 'vmmem', 'System', 'SearchIndexer'
    $rows | Sort-Object 'CPU % of one core' -Descending | Select-Object -First $top | Format-Table -AutoSize | Out-String -Width 160
    $rows | Where-Object { $_.Program -in $watched } | Format-Table -AutoSize | Out-String -Width 160
    'cores {0}; network received {1:F3} MB/s, sent {2:F3} MB/s' -f $cores, (($nb[0] - $na[0]) / $s / 1e6), (($nb[1] - $na[1]) / $s / 1e6)
}

function Step($name, [scriptblock]$body) {
    if ($Only.Count -and $name -notin $Only) { return }
    if ($clock.Elapsed.TotalMinutes -gt 11 -and $name -ne 'sample') { "== $name skipped: time limit"; return }
    $before = Read-Programs; $w = [Diagnostics.Stopwatch]::StartNew()
    "== $name"
    try { & $body } catch { "FAILED: $($_.Exception.Message)" }
    $after = Read-Programs
    $used = foreach ($p in $after.Keys) { if ($before[$p]) { [pscustomobject]@{ P = $p; S = $after[$p][0] - $before[$p][0] } } }
    $d = $used | Sort-Object S -Descending | Select-Object -First 8 | ForEach-Object { '{0} {1:F1}' -f $_.P, $_.S }
    "   ({0:F0} s; CPU seconds: {1})" -f $w.Elapsed.TotalSeconds, ($d -join ', ')
}

$clock = [Diagnostics.Stopwatch]::StartNew()
$temp = Join-Path ([IO.Path]::GetTempPath()) ('syncia-measure-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
[void](New-Item -ItemType Directory $temp)
try {
    if (-not $Only.Count -or ($Only | Where-Object { $_ -ne 'sample' })) {
        Add-Type -TypeDefinition ([IO.File]::ReadAllText((Join-Path $PSScriptRoot 'Probe.cs')))
    }
    $ubuntu = $false

    Step 'system' {
        $o = Get-CimInstance Win32_OperatingSystem; $c = Get-CimInstance Win32_ComputerSystem; $p = Get-CimInstance Win32_Processor | Select-Object -First 1
        "$($o.Caption) build $($o.BuildNumber); $($p.Name); $([Environment]::ProcessorCount) threads; $([math]::Round($c.TotalPhysicalMemory / 1GB)) GB, free $([math]::Round($o.FreePhysicalMemory / 1MB, 1)) GB"
        "hypervisor running: $($c.HypervisorPresent)"
        Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | ForEach-Object { "$($_.DeviceID) $($_.FileSystem) $([math]::Round($_.FreeSpace / 1GB)) GB free of $([math]::Round($_.Size / 1GB))" }
        try { $m = Get-MpComputerStatus; "Defender real-time: $($m.RealTimeProtectionEnabled); Smart App Control: $($m.SmartAppControlState)" } catch { 'Defender status not readable' }
        $b = Get-CimInstance Win32_Battery; if ($b) { "battery status $($b.BatteryStatus) (2 = mains), $($b.EstimatedChargeRemaining) %" }
        try { Get-NetConnectionProfile | ForEach-Object { "network category: $($_.NetworkCategory)" } } catch { }
        (powercfg /a) | Where-Object { $_.Trim() } | Select-Object -First 4
    }
    Step 'sample' {
        $a = Read-Programs; $na = Read-Network; $s = [Diagnostics.Stopwatch]::StartNew()
        Start-Sleep -Seconds ($Minutes * 60)
        $b = Read-Programs; $nb = Read-Network
        Show-Usage $a $b $na $nb $s.Elapsed.TotalSeconds 12
    }
    Step 'read' {
        $d = Join-Path $temp 'read'
        [Probe]::Create($d, 5000, 3000, 1, 1); Start-Sleep 2
        [Probe]::ReadHash('first open and hash', $d, 5000, 1); [Probe]::ReadHash('second', $d, 5000, 1)
        $e = Join-Path $temp 'read4'
        [Probe]::Create($e, 5000, 3000, 4, 9000); Start-Sleep 2
        [Probe]::ReadHash('first open and hash', $e, 5000, 4); [Probe]::ReadHash('second', $e, 5000, 4)
    }
    Step 'replace' {
        foreach ($aside in $true, $false) {
            foreach ($threads in 1, 4) {
                $d = Join-Path $temp "rep$aside$threads"
                [void][Probe]::Create($d, 3000, 3000, 4, 5)
                [Probe]::Replace($d, (Join-Path $temp "work$aside$threads"), 3000, 3000, $threads, $aside)
            }
        }
        [Probe]::OpenTargets($temp); [Probe]::RenameDir($temp)
    }
    Step 'flush' { $d = Join-Path $temp 'flush'; [void](New-Item -ItemType Directory $d); [Probe]::Flush($d) }
    Step 'watch' {
        [Probe]::Watch((Join-Path $temp 'watch1'), 10000, 1MB)
        [Probe]::Watch((Join-Path $temp 'watch2'), 10000, 64KB)
    }
    Step 'list' {
        [Probe]::List($Root, @('node_modules', 'target', '.venv', '__pycache__', '.mypy_cache', '.pytest_cache', '.ruff_cache', '.tox', '.nox', '.gradle', '.next', '.turbo', '.parcel-cache', '.stversions', 'trace_cache'), 120)
    }
    Step 'wsl' {
        $env:WSL_UTF8 = '1'
        $running = @(wsl.exe -l --running -q 2>$null | Where-Object { $_.Trim() })
        "Ubuntu already running: $($running.Count -gt 0)"
        $w = [Diagnostics.Stopwatch]::StartNew(); wsl.exe --exec true; if ($LASTEXITCODE) { throw "wsl.exe returned $LASTEXITCODE" }
        "first call $($w.ElapsedMilliseconds) ms"
        $t = foreach ($i in 1..10) { $w.Restart(); wsl.exe --exec true; $w.ElapsedMilliseconds }
        "next ten: $($t -join ' ') ms"
        # cmd's pipe carries raw bytes; PowerShell's does not.
        $w.Restart(); cmd /c 'wsl.exe --exec head -c 1073741824 /dev/zero | wsl.exe --exec sha256sum'
        "1 GB out of and back into Ubuntu: $([math]::Round(1073.7 / $w.Elapsed.TotalSeconds)) MB/s"
        $script = (wsl.exe --exec wslpath -a ((Join-Path $PSScriptRoot 'measure.sh') -replace '\\', '/')).Trim()
        $shared = (wsl.exe --exec wslpath -a ($temp -replace '\\', '/')).Trim()
        wsl.exe --exec bash $script $shared
    }
}
finally {
    Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
    "temporary folder removed: $(-not (Test-Path -LiteralPath $temp)); total $([math]::Round($clock.Elapsed.TotalMinutes, 1)) min"
}

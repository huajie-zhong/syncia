# Runs in the test VM.   disks.ps1 new                       format the recorded disk as T:
#                        disks.ps1 check <seed> <batches> [variant]   let NTFS repair each cut disk, then check it
#                        disks.ps1 recover <seed> <batches> <host:port> [variant]   only recover one disk, for a second cut
#                        disks.ps1 look  ...                       the same for one disk, with look.py
#                        disks.ps1 write <seed> <steps> <syncia variant> <host:port>   Syncia's own test works on T:
param([string]$Kind, [int]$Seed, [int]$Batches, [string]$Variant = '', [string]$More = '')
$ErrorActionPreference = 'Stop'
if ($Kind -eq 'new') {
    $d = Get-Disk | Where-Object { $_.Size -lt 1GB }
    if (@($d).Count -ne 1) { throw 'expected one small disk' }
    if ($d.IsOffline) { $d | Set-Disk -IsOffline $false }; if ($d.IsReadOnly) { $d | Set-Disk -IsReadOnly $false }
    $d | Initialize-Disk -PartitionStyle MBR -PassThru | New-Partition -UseMaximumSize -DriveLetter T | Format-Volume -FileSystem NTFS -NewFileSystemLabel test | Out-Null
    Get-PhysicalDisk | Format-Table DeviceId, BusType, Size | Out-String
    fsutil fsinfo ntfsinfo T: | Select-Object -First 8
    exit
}
$env:CUT_MISTAKE = "$Variant".Split(':')[1]; if (-not $env:CUT_MISTAKE) { Remove-Item env:CUT_MISTAKE -ErrorAction Ignore }
if ($Kind -eq 'write') {
    $env:CUT_DIR = 'T:\'; $env:CUT_SEED = $Seed; $env:CUT_STEPS = $Batches; $env:CUT_HOST = $More
    C:\syncia\cut.exe cut_write --exact --ignored --nocapture
    exit $LASTEXITCODE
}
$plan = Get-Content C:\syncia\plan.json -Raw | ConvertFrom-Json
$jobs = foreach ($d in Get-Disk | Where-Object { $_.Size -lt 1GB }) {
    if ($d.IsOffline) { $d | Set-Disk -IsOffline $false }; if ($d.IsReadOnly) { $d | Set-Disk -IsReadOnly $false }
    $k = [int]((Get-Disk $d.Number).Signature - 0x53590000); $path = "C:\cut\$k"
    [void](New-Item -ItemType Directory -Force $path)
    $p = Get-Partition -DiskNumber $d.Number | Select-Object -First 1
    $p | Add-PartitionAccessPath -AccessPath $path
    $o = "C:\cut\$k.txt"
    $a = @(if ($Kind -eq 'look') { 'C:\syncia\look.py' } elseif ($Kind -eq 'recover') { 'C:\syncia\crash.py', 'recover' } else { 'C:\syncia\crash.py', 'check' }) + @($path, $Seed, $Batches) + @(if ($Kind -eq 'recover') { $Variant, $More } else { $plan[$k].acked, $Variant }) | Where-Object { "$_" }
    $program = 'C:\syncia\python\python.exe'
    if ($Variant -like 'syncia*') {
        $program = 'C:\syncia\cut.exe'; $a = 'cut_check', '--exact', '--ignored', '--nocapture'
        $env:CUT_DIR = $path; $env:CUT_ACKED = $plan[$k].acked; $env:CUT_ACKS = 'C:\syncia\acks.json'
    }
    @{ K = $k; Out = $o; P = Start-Process $program -ArgumentList $a -RedirectStandardOutput $o -RedirectStandardError "$o.err" -PassThru -WindowStyle Hidden }
}
foreach ($j in $jobs) {
    $j.P.WaitForExit()
    $t = (Get-Content $j.Out -Raw) + ''
    if ($Variant -like 'syncia*' -and $t -match '(?m)^REPAIR') {
        # NTFS itself is damaged, and Syncia stopped. After the repair the same check must pass.
        $path = "C:\cut\$($j.K)"; chkdsk $path /f /x > "$path.chkdsk"
        $env:CUT_DIR = $path; $env:CUT_ACKED = $plan[$j.K].acked; $env:CUT_ACKS = 'C:\syncia\acks.json'
        Start-Process C:\syncia\cut.exe -ArgumentList 'cut_check', '--exact', '--ignored', '--nocapture' -RedirectStandardOutput $j.Out -RedirectStandardError "$($j.Out).err" -Wait -WindowStyle Hidden
        $t = (Get-Content $j.Out -Raw) -replace '(?m)^{"', '{"stopped":1,"'
    }
    if ($Variant -like 'syncia*') { $t = @($t -split "`n" | Where-Object { $_.StartsWith('{') }) -join '' }
    if (-not $t.Trim()) { $t = ((Get-Content "$($j.Out).err" -Raw) + '') -replace '\s+', ' '; $t = $t.Substring([math]::Max(0, $t.Length - 400)) }
    "RESULT $($j.K) $($t.Trim())"
}

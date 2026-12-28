# First logon in the test VM: ssh for the key on the config disc, Python, and our scripts.
$ErrorActionPreference = 'Stop'
$cd = $PSScriptRoot
[void](New-Item -ItemType Directory -Force C:\syncia)
Start-Transcript C:\syncia\setup.log | Out-Null
Copy-Item "$cd\crash.py", "$cd\disks.ps1" C:\syncia
Expand-Archive "$cd\python.zip" C:\syncia\python
if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) { Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 | Out-Null }
Start-Service sshd                                                    # creates its folder and keys
$f = 'C:\ProgramData\ssh\administrators_authorized_keys'
Copy-Item "$cd\key.pub" $f
icacls $f /inheritance:r /grant 'Administrators:F' /grant 'SYSTEM:F' | Out-Null
Set-ItemProperty -Path HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU -Name NoAutoUpdate -Value 1 -Type DWord -ErrorAction SilentlyContinue
Set-Service sshd -StartupType Automatic; Restart-Service sshd
Set-NetFirewallProfile -All -Enabled False                            # reachable only from the laptop's own loopback
'Defender real-time: ' + (Get-MpComputerStatus -ErrorAction SilentlyContinue).RealTimeProtectionEnabled
Stop-Transcript | Out-Null

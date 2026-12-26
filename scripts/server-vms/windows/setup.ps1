# Runs once, at the first logon of the unattended installation, from the second disc.
$ErrorActionPreference = 'Stop'
Start-Transcript -Path C:\switchyard-setup.log

# Test accounts: not administrators, allowed to use Remote Desktop (SID S-1-5-32-555).
foreach ($line in Get-Content (Join-Path $PSScriptRoot 'users.txt')) {
    $name, $password = $line -split ':', 2
    $secure = ConvertTo-SecureString $password -AsPlainText -Force
    New-LocalUser -Name $name -Password $secure -PasswordNeverExpires | Out-Null
    Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $name
    Add-LocalGroupMember -SID 'S-1-5-32-555' -Member $name
}

# A private network, never asleep.
Get-NetConnectionProfile | Set-NetConnectionProfile -NetworkCategory Private
powercfg /change standby-timeout-ac 0
powercfg /change hibernate-timeout-ac 0
powercfg /change monitor-timeout-ac 0

# OpenSSH Server is an optional feature of Windows 11; it comes from Windows Update.
if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) {
    foreach ($attempt in 1..10) {
        try {
            Add-WindowsCapability -Online -Name 'OpenSSH.Server~~~~0.0.1.0'
            break
        } catch {
            Write-Output "OpenSSH Server, attempt ${attempt}: $_"
            Start-Sleep -Seconds 30
        }
    }
}
# The first start writes the host keys and the default configuration.
Start-Service sshd
Stop-Service sshd
$ssh = Join-Path $env:ProgramData 'ssh'
New-Item -ItemType Directory -Force "$ssh\keys" | Out-Null
# Only SYSTEM and Administrators may change who logs in with which key.
icacls "$ssh\keys" /inheritance:r /grant '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
foreach ($name in 'keyuser', 'phraseuser') {
    Copy-Item (Join-Path $PSScriptRoot "$name.pub") "$ssh\keys\$name"
}
@'
PubkeyAuthentication yes
PasswordAuthentication yes
AuthorizedKeysFile __PROGRAMDATA__/ssh/keys/%u
Subsystem sftp sftp-server.exe
Match User keyuser,phraseuser
    PasswordAuthentication no
'@ | Set-Content -Encoding ascii "$ssh\sshd_config"
New-Item -Path 'HKLM:\SOFTWARE\OpenSSH' -Force | Out-Null
New-ItemProperty -Path 'HKLM:\SOFTWARE\OpenSSH' -Name DefaultShell -PropertyType String -Force `
    -Value "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" | Out-Null
Remove-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -ErrorAction SilentlyContinue
New-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -DisplayName 'OpenSSH Server' -Direction Inbound `
    -Protocol TCP -LocalPort 22 -Action Allow -Profile Any | Out-Null
Set-Service sshd -StartupType Automatic

# Remote Desktop with Network Level Authentication.
$ts = 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server'
Set-ItemProperty $ts -Name fDenyTSConnections -Value 0
Set-ItemProperty "$ts\WinStations\RDP-Tcp" -Name UserAuthentication -Value 1
Set-ItemProperty "$ts\WinStations\RDP-Tcp" -Name SecurityLayer -Value 2
Enable-NetFirewallRule -Group '@FirewallAPI.dll,-28752'

# Let the virtual power button shut the machine down, and leave Windows Update off.
Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' `
    -Name ShutdownWithoutLogon -Value 1
Stop-Service wuauserv -ErrorAction SilentlyContinue
Set-Service wuauserv -StartupType Disabled

# No automatic logon from now on.
$winlogon = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon'
Set-ItemProperty $winlogon -Name AutoAdminLogon -Value '0'
Remove-ItemProperty $winlogon -Name DefaultPassword -ErrorAction SilentlyContinue

Start-Service sshd
Set-Content C:\switchyard-ready 'ready'
Stop-Transcript
logoff

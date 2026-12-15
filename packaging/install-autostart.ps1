# install-autostart.ps1 — Register basalt-monitor as a Windows login autostart task.
# Run as current user (no admin required).
# Usage: powershell -ExecutionPolicy Bypass -File install-autostart.ps1 [-Uninstall]

param(
    [switch]$Uninstall
)

$TaskName = "BasaltMonitor"
$ErrorActionPreference = "Stop"

# Locate the executable.
$ExePath = (Get-Command basalt-monitor -ErrorAction SilentlyContinue).Source
if (-not $ExePath) {
    $ExePath = Join-Path $env:USERPROFILE ".cargo\bin\basalt-monitor.exe"
}
if (-not (Test-Path $ExePath)) {
    Write-Error "basalt-monitor not found. Install it first: cargo install --path ."
    exit 1
}

if ($Uninstall) {
    $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    if ($task) {
        Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false
        Write-Host "Autostart task '$TaskName' removed."
    } else {
        Write-Host "No autostart task found."
    }
    exit 0
}

# Remove existing task if present.
$existing = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
if ($existing) {
    Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false
}

# Create a new logon-triggered task.
$Action = New-ScheduledTaskAction -Execute $ExePath
$Trigger = New-ScheduledTaskTrigger -AtLogOn
$Settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable

Register-ScheduledTask -TaskName $TaskName -Action $Action -Trigger $Trigger -Settings $Settings -Description "Basalt Monitor HUD" | Out-Null

Write-Host "Autostart task '$TaskName' registered. basalt-monitor will start at next logon."
Write-Host "To remove: powershell -File $($MyInvocation.MyCommand.Path) -Uninstall"
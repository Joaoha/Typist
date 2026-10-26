<#
.SYNOPSIS
    Silent, per-machine install of Typist for an Intune Win32 app.

.DESCRIPTION
    Runs in the SYSTEM context (Intune "Install behaviour: System"). Installs
    the signed Typist MSI that sits next to this script, optionally applies the
    offline-only managed policy and pre-stages speech models, and returns the
    MSI exit code so Intune can interpret it (0 success, 3010 soft reboot,
    1641 hard reboot, 1618 retry later).

    Install command line (Intune):
        powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\Install-Typist.ps1
        powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\Install-Typist.ps1 -OfflineOnly -StageModels

    The MSI is per-machine (C:\Program Files\Typist). User data, settings and
    API keys are per user and are never touched by install or uninstall; see
    Remove-TypistUserData.ps1 for deliberate data removal.

.PARAMETER MsiName
    MSI file name. Default: the single Typist_*_x64*.msi in this folder.
.PARAMETER OfflineOnly
    Also write the offline-only policy (HKLM\SOFTWARE\Policies\Typist). Prefer
    an Intune ADMX / Settings Catalog profile (deploy/windows/policy) so policy
    is managed separately from the app; this switch is for simple estates.
.PARAMETER StageModels
    Copy any model files in .\models next to this script to
    %ProgramData%\Typist\models, where Typist installs them (after SHA-256
    verification) without downloading.
.PARAMETER AllowUnsignedForLabPilot
    Skip the Authenticode check. Only for an isolated lab pilot of an unsigned
    build; never for a production assignment.
.PARAMETER LogDir
    Where the verbose MSI log is written. Default: %ProgramData%\Typist\Logs.
#>
[CmdletBinding()]
param(
    [string]$MsiName = "",
    [switch]$OfflineOnly,
    [switch]$StageModels,
    [switch]$AllowUnsignedForLabPilot,
    [string]$LogDir = (Join-Path $env:ProgramData "Typist\Logs")
)

# Intune runs Win32 app commands in a 32-bit process, where HKLM\SOFTWARE is
# redirected to WOW6432Node. Typist is 64-bit (its MSI registers, and it reads
# policy from, the 64-bit view), so re-run this script in 64-bit PowerShell.
if ([Environment]::Is64BitOperatingSystem -and -not [Environment]::Is64BitProcess) {
    $ps64 = Join-Path $env:SystemRoot "Sysnative\WindowsPowerShell\v1.0\powershell.exe"
    $forward = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $PSCommandPath)
    foreach ($name in $PSBoundParameters.Keys) {
        $value = $PSBoundParameters[$name]
        if ($value -is [System.Management.Automation.SwitchParameter]) {
            if ($value.IsPresent) { $forward += "-$name" }
        } else {
            $forward += @("-$name", "$value")
        }
    }
    & $ps64 @forward
    exit $LASTEXITCODE
}

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path

if (-not [Environment]::Is64BitOperatingSystem) {
    Write-Output "Typist requires 64-bit Windows."
    exit 1
}

if ($MsiName) {
    $msi = Join-Path $here $MsiName
} else {
    $candidates = @(Get-ChildItem -Path $here -Filter "Typist_*_x64*.msi" -File)
    if ($candidates.Count -ne 1) {
        Write-Output "Expected exactly one Typist_*_x64*.msi next to this script, found $($candidates.Count)."
        exit 1
    }
    $msi = $candidates[0].FullName
}
if (-not (Test-Path $msi)) { Write-Output "MSI not found: $msi"; exit 1 }

# Refuse unsigned or tampered packages.
$sig = Get-AuthenticodeSignature -FilePath $msi
if ($sig.Status -ne "Valid" -and -not $AllowUnsignedForLabPilot) {
    Write-Output "The MSI signature is not valid ($($sig.Status)); refusing to install."
    exit 1
}

New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
$log = Join-Path $LogDir ("install-{0:yyyyMMdd-HHmmss}.log" -f (Get-Date))

if ($OfflineOnly) {
    $key = "HKLM:\SOFTWARE\Policies\Typist"
    New-Item -Path $key -Force | Out-Null
    New-ItemProperty -Path $key -Name "DisableExternalProcessing" -PropertyType DWord -Value 1 -Force | Out-Null
    New-ItemProperty -Path $key -Name "DisableUpdateChecks" -PropertyType DWord -Value 1 -Force | Out-Null
    New-ItemProperty -Path $key -Name "DisableModelDownloads" -PropertyType DWord -Value 1 -Force | Out-Null
}

if ($StageModels) {
    $source = Join-Path $here "models"
    $target = Join-Path $env:ProgramData "Typist\models"
    if (Test-Path $source) {
        New-Item -ItemType Directory -Force -Path $target | Out-Null
        # Users may read but not change staged models (every file is also
        # SHA-256 verified by Typist before use).
        icacls $target /inheritance:r /grant:r "*S-1-5-18:(OI)(CI)F" "*S-1-5-32-544:(OI)(CI)F" "*S-1-5-32-545:(OI)(CI)RX" | Out-Null
        Get-ChildItem -Path $source -File | Copy-Item -Destination $target -Force
    }
}

$arguments = "/i `"$msi`" /qn /norestart /l*v `"$log`""
$process = Start-Process -FilePath "msiexec.exe" -ArgumentList $arguments -Wait -PassThru
exit $process.ExitCode

<#
.SYNOPSIS
    Silent uninstall of the per-machine Typist MSI for an Intune Win32 app.

.DESCRIPTION
    Finds Typist's MSI product code in the 64-bit uninstall registry and runs
    msiexec /x silently. This removes the program only: each user's settings,
    history, recordings, downloaded models and saved API keys are left in place
    (an uninstall must not destroy user data). Use Remove-TypistUserData.ps1
    for deliberate removal, and remove the managed policy through the Intune
    profile that set it.

    Uninstall command line (Intune):
        powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\Uninstall-Typist.ps1
#>
[CmdletBinding()]
param(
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

$roots = @(
    "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"
)
$products = foreach ($root in $roots) {
    Get-ChildItem -Path $root -ErrorAction SilentlyContinue | ForEach-Object {
        $p = Get-ItemProperty -Path $_.PSPath -ErrorAction SilentlyContinue
        if ($p.DisplayName -eq "Typist" -and $_.PSChildName -match '^\{[0-9A-Fa-f-]{36}\}$') {
            $_.PSChildName
        }
    }
}

if (-not $products) {
    Write-Output "Typist (MSI) is not installed."
    exit 0
}

New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
$exit = 0
foreach ($code in $products | Select-Object -Unique) {
    $log = Join-Path $LogDir ("uninstall-{0:yyyyMMdd-HHmmss}.log" -f (Get-Date))
    $process = Start-Process -FilePath "msiexec.exe" -ArgumentList "/x $code /qn /norestart /l*v `"$log`"" -Wait -PassThru
    if ($process.ExitCode -ne 0 -and $process.ExitCode -ne 3010) { $exit = $process.ExitCode }
    elseif ($exit -eq 0) { $exit = $process.ExitCode }
}
exit $exit

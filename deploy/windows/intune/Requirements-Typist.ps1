<#
.SYNOPSIS
    Intune Win32 app requirement script for Typist.

.DESCRIPTION
    Outputs "True" when the device can run Typist, otherwise "False" with no
    other output. Configure the requirement rule in Intune as:
        Output data type: String, Operator: Equals, Value: True
        Run script as 32-bit process on 64-bit clients: No
        Run this script using the logged on credentials: No

    Checks:
      - 64-bit Windows 10 1809 (build 17763) or later on x64 hardware
        (Typist's Windows packages are built for x64; Windows on Arm devices
        need the separate ARM64 build and are out of scope here);
      - Microsoft Edge WebView2 Runtime installed per machine (the enterprise
        build does not download it; deploy it first or as a dependency).
#>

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
$ErrorActionPreference = "SilentlyContinue"

function Test-TypistRequirement {
    if (-not [Environment]::Is64BitOperatingSystem) { return $false }
    if ($env:PROCESSOR_ARCHITECTURE -ne "AMD64" -and $env:PROCESSOR_ARCHITEW6432 -ne "AMD64") { return $false }

    $build = [int](Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion").CurrentBuildNumber
    if ($build -lt 17763) { return $false }

    # WebView2 Evergreen Runtime client id (Microsoft documentation:
    # "Detect if a WebView2 Runtime is already installed").
    $clientId = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
    $keys = @(
        "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\$clientId",
        "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$clientId"
    )
    foreach ($key in $keys) {
        $pv = (Get-ItemProperty -Path $key -Name pv).pv
        if ($pv -and $pv -ne "0.0.0.0") { return $true }
    }
    return $false
}

if (Test-TypistRequirement) { Write-Output "True" } else { Write-Output "False" }
exit 0

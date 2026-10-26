<#
.SYNOPSIS
    Intune Win32 app detection script for Typist.

.DESCRIPTION
    Detected (exit 0 and text on STDOUT) only when ALL of these hold:
      - a per-machine uninstall entry named "Typist" exists in the 64-bit
        registry view with DisplayVersion >= $RequiredVersion;
      - its install location contains typist.exe;
      - typist.exe carries a valid Authenticode signature (skip with
        -AllowUnsigned for a lab pilot only).
    Otherwise: no output, exit 1 (Intune treats it as not installed).

    Set $RequiredVersion to the exact version of the package being deployed
    (the -Version used for scripts/build-windows.ps1). Intune runs detection
    scripts without parameters, so edit the default below per package; keep
    "Run script as 32-bit process on 64-bit clients" = No.
#>
param(
    [string]$RequiredVersion = "1.0.0",
    [switch]$AllowUnsigned
)

$ErrorActionPreference = "SilentlyContinue"

function ConvertTo-Version([string]$text) {
    $v = $null
    if ([version]::TryParse(($text -replace '[^0-9.]', ''), [ref]$v)) { return $v }
    return $null
}

$required = ConvertTo-Version $RequiredVersion
if (-not $required) { exit 1 }

$entries = Get-ChildItem -Path "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall" |
    ForEach-Object { Get-ItemProperty -Path $_.PSPath } |
    Where-Object { $_.DisplayName -eq "Typist" }

foreach ($entry in $entries) {
    $installed = ConvertTo-Version $entry.DisplayVersion
    if (-not $installed -or $installed -lt $required) { continue }

    $location = $entry.InstallLocation
    if (-not $location) { $location = Join-Path $env:ProgramFiles "Typist" }
    $exe = Join-Path $location "typist.exe"
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { continue }

    if (-not $AllowUnsigned) {
        $sig = Get-AuthenticodeSignature -FilePath $exe
        if ($sig.Status -ne "Valid") { continue }
    }

    Write-Output "Typist $installed detected at $exe"
    exit 0
}

exit 1

<#
.SYNOPSIS
    Deliberately remove Typist's data and saved API keys for the current user.

.DESCRIPTION
    This is NOT part of uninstall. It permanently deletes, for the user it runs
    as (Intune: "Run this script using the logged on credentials: Yes"):
      - %APPDATA%\com.joao.typist      settings, history database, recordings,
                                       downloaded models
      - %LOCALAPPDATA%\com.joao.typist logs and WebView2 cache
      - Windows Credential Manager entries created by Typist (provider API
        keys, service "com.joao.typist")
    Typist must not be running. Machine-wide items (the program, the
    %ProgramData%\Typist model cache, managed policy) are not touched.

    Without -Delete it only lists what it would delete, so a mistaken
    assignment changes nothing. Intune scripts run non-interactively, so there
    is deliberately no confirmation prompt: the switch is the confirmation.

    The credential target format ("<account>.com.joao.typist") is the keyring
    crate's Windows Credential Manager convention; confirm it on a pilot
    device with `cmdkey /list` before wide use.

.PARAMETER Delete
    Actually delete. Without it the script is a dry run.

.EXAMPLE
    .\Remove-TypistUserData.ps1            # dry run (report only)
.EXAMPLE
    .\Remove-TypistUserData.ps1 -Delete    # delete
#>
[CmdletBinding()]
param(
    [switch]$Delete
)

$ErrorActionPreference = "Stop"
$identifier = "com.joao.typist"

if (Get-Process -Name "typist" -ErrorAction SilentlyContinue) {
    Write-Output "Typist is running; close it first."
    exit 1
}

$folders = @(
    (Join-Path $env:APPDATA $identifier),
    (Join-Path $env:LOCALAPPDATA $identifier)
) | Where-Object { $_ -and (Test-Path -LiteralPath $_) }

# keyring's Windows store writes generic credentials whose target ends in
# ".com.joao.typist" (e.g. "post-process-api-key:openai.com.joao.typist").
$targets = @(cmdkey /list | ForEach-Object {
        if ($_ -match 'Target:\s*(?:LegacyGeneric:target=)?(.+)$') { $Matches[1].Trim() }
    } | Where-Object { $_ -like "*.$identifier" -or $_ -like "*$identifier*" })

if (-not $folders -and -not $targets) {
    Write-Output "No Typist data found for $env:USERNAME."
    exit 0
}

foreach ($folder in $folders) {
    if ($Delete) {
        Remove-Item -LiteralPath $folder -Recurse -Force
        Write-Output "Deleted $folder"
    } else {
        Write-Output "Would delete $folder"
    }
}
foreach ($target in $targets) {
    if ($Delete) {
        cmdkey /delete:$target | Out-Null
        Write-Output "Deleted credential $target"
    } else {
        Write-Output "Would delete credential $target"
    }
}
exit 0

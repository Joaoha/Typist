# Deploying Typist on Windows with Intune

Status: the packaging scripts and Intune templates are in this repository, but
**no signed Typist build exists yet** and none of this has been run on a
managed device. See "Readiness and blockers" at the end before assigning the
app to anyone.

Supported: 64-bit Windows 10 1809 or later and Windows 11 on **x64**. An
ARM64 build exists in CI but is not covered by these templates.

## 1. Build a uniquely versioned, signed package

Every package you upload to Intune must have a new, higher version. MSI major
upgrades, Intune detection and supersedence all compare it.

```powershell
# On the x64 build PC (see BUILD.md / scripts/build-windows.ps1):
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Enterprise -Version 1.0.1
```

`-Enterprise` merges `src-tauri/tauri.enterprise.conf.json`: per-machine NSIS
install, no WebView2 bootstrapper download (WebView2 becomes a prerequisite)
and no updater artifacts. Output, in `Desktop\Typist-installers`:
`Typist_1.0.1_x64_en-US.msi`, the NSIS `.exe`, `SHA256SUMS.txt` and
`BUILDINFO.txt` (commit, version, signed state).

Use the **MSI** for Intune. It installs per machine to
`C:\Program Files\Typist`, registers a standard uninstall entry and upgrades
older Typist MSIs in place (Tauri derives a stable UpgradeCode from the binary
name; do not rename the product or binary between releases).

Signing: a local build is unsigned. Produce release packages through the
protected signing path ([signing-and-provenance.md](signing-and-provenance.md))
and check `Get-AuthenticodeSignature Typist_*.msi` reports `Valid` before
packaging. Release builds are signed with Xenon's internal code-signing
certificate, so a device reports `Valid` only once it has the
`intune-typist-codesign-trust` profile (compliance-as-code). Assign that
profile to a group before, or together with, the Typist app.
`Install-Typist.ps1` and `Detect-Typist.ps1` refuse unsigned or untrusted
files unless you pass the lab-only switches.

Record the SHA-256 of the MSI you package alongside the Intune app version.

## 2. Prepare the .intunewin

Folder layout:

```
Typist-1.0.1\
  Typist_1.0.1_x64_en-US.msi
  Install-Typist.ps1           (deploy/windows/intune)
  Uninstall-Typist.ps1
  models\                      (optional, pre-staged models, see model-prestaging.md)
```

```
IntuneWinAppUtil.exe -c Typist-1.0.1 -s Install-Typist.ps1 -o out
```

## 3. Win32 app settings

| Setting                  | Value                                                                                                                                                           |
| ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Install command          | `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\Install-Typist.ps1` (add `-StageModels` if `models\` is included)                                    |
| Uninstall command        | `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\Uninstall-Typist.ps1`                                                                                |
| Install behaviour        | System                                                                                                                                                          |
| Device restart behaviour | Determine behaviour based on return codes                                                                                                                       |
| Return codes             | 0 success, 3010 soft reboot, 1641 hard reboot, 1618 retry                                                                                                       |
| Requirements             | x64; minimum OS Windows 10 1809; plus script `Requirements-Typist.ps1` (String, Equals, `True`, 64-bit, system context)                                         |
| Detection                | Custom script `Detect-Typist.ps1`, run as 64-bit. Edit `$RequiredVersion` in the copy you upload to the package's version.                                      |
| Dependencies             | Microsoft Edge WebView2 Runtime (Evergreen, per machine) as a separate Win32 app, or rely on Windows 11 where it is built in. The requirement script checks it. |

Prefer applying policy through a separate configuration profile (Import ADMX,
`deploy/windows/policy`, see [managed-policy.md](managed-policy.md)) rather
than `-OfflineOnly`, so policy and app versions can change independently.

## 4. Supersedence, upgrade and rollback

- **Upgrade**: create a new Win32 app for the new version and add supersedence
  on the previous app with "Uninstall previous version" = **No**. The MSI
  major upgrade replaces the older version in place and keeps user data.
- **Rollback**: re-assign the previous app version (or create supersedence from
  the old version over the new one) with "Uninstall previous version" =
  **Yes**: the newer MSI is removed first, then the older one installed. User
  data stays (uninstall never deletes it), but a settings file written by a
  newer version may contain fields the older one ignores; review the release
  notes for data-format changes before rolling back. Keep the previous
  `.intunewin`, MSI hash and detection script version for at least one
  release.
- Never upload two different builds with the same version number.

## 5. Prerequisites and standard users

- **Standard users**: after the per-machine install, Typist runs entirely in
  the user's context. Settings, history, recordings and models live in
  `%APPDATA%\com.joao.typist`; logs and the WebView2 cache in
  `%LOCALAPPDATA%\com.joao.typist`. Start-with-Windows uses the per-user `Run`
  key. Global shortcuts and pasting use standard input APIs. No step needs
  admin rights.
- **Microphone**: Windows Settings > Privacy & security > Microphone must
  allow microphone access and "Let desktop apps access your microphone". If
  your Intune privacy profile (Privacy CSP `LetAppsAccessMicrophone`) or a
  security baseline denies desktop apps, Typist cannot record; it shows a
  microphone permission screen with a link to the Windows setting.
- **WebView2**: Evergreen runtime, per machine (see dependencies above).
- **SmartScreen / application control**: deploy only signed builds. If you run
  WDAC or AppLocker, allow the publisher certificate used for signing.
- Elevated processes: Windows blocks simulated input into elevated windows;
  dictation into an app running as administrator will not paste.

## 6. Uninstall vs. data removal

Uninstall (`Uninstall-Typist.ps1`) removes the program only. Each user's
settings, transcription history, recordings, downloaded models and saved API
keys remain. To remove them deliberately, run
`Remove-TypistUserData.ps1 -Delete` **as the user** (Intune platform script
with "Run this script using the logged on credentials: Yes"). Without
`-Delete` it only reports what it would remove. Remove the managed policy by
unassigning its configuration profile, and remove `%ProgramData%\Typist`
(staged models and install logs) separately if no longer needed.

## 7. Logs for support

- Install/uninstall: `%ProgramData%\Typist\Logs\*.log` (MSI verbose logs).
- App: `%LOCALAPPDATA%\com.joao.typist\logs\typist.log` (Info by default; it
  never contains transcripts, prompts, vocabulary or API keys).

## Readiness and blockers

| Item                                                                                                                 | State                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| -------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Native Windows build                                                                                                 | Azure DevOps `typist-windows-release` run 2367 (commit `b582619`): unsigned `Typist_1.0.2_x64_en-US.msi` (SHA-256 `3d7af964fe3d2b2e6da00e1f344701a460255c3fac0faedb23089ae39b288076`) and NSIS setup built on windows-2022, with the Khronos Vulkan loader bundled. Native Windows unit tests: 142 passed (run 2345).                                                                                                                                                                                                                                                                                                                                                                                                             |
| Packaging scripts, detection, requirements, uninstall, data removal                                                  | **Passed on a hosted Windows agent** (`typist-windows-install-test` run 2376 against 1.0.2, no GPU): checksums verified; requirements script returns True from 32-bit PowerShell; detection reports not installed; install from 32-bit host exits 0; files and offline policy present in the 64-bit registry view; detection finds 1.0.2, rejects a higher version and rejects the unsigned exe without the lab-only switch; build ships `vulkan-1.dll`; app starts hidden, logs `Managed policy active (source: WindowsRegistry, offline-only: true)` at Info only; uninstall removes the app and keeps user data; data removal is a dry run unless `-Delete`. Runs as an admin on a server image, not as SYSTEM through Intune. |
| ADMX / ADML                                                                                                          | In repo, well-formed XML, keys checked by unit test. **Not yet imported into Intune.**                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Signed MSI                                                                                                           | **Blocked on Microsoft**: Artifact Signing account `typistsigning` (Sponsorship subscription, `rg-typist-signing-prod`, Japan East) exists; organisation identity validation for XENON SYSTEMS PTY LTD (ABN 39 074 339 316) was submitted on 27 Oct 2026 and is In Progress. The signing variable group and certificate profile follow once it completes. The protected path exists: environment `typist-release-signing` (approval + typist-main branch check) and the opt-in `sign` stage of `typist-windows-release`.                                                                                                                                                                                                          |
| Device testing (standard-user run, microphone, dictation into another app, upgrade, rollback, Intune SYSTEM install) | **Not done**: needs an interactive Windows 11 VM (planned on the Sponsorship subscription with auto-shutdown) and, for the final pass, a signed build.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Intune app creation and assignment                                                                                   | Not done (out of scope; needs approval).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |

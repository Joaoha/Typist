# Code signing and build provenance

**No Typist binary built from this repository is signed today.** Earlier
release installers were explicitly unsigned, and the Windows build path never
configured a signing command. Nothing in this repository contains or invents
a certificate. This page lists what is needed and how the pipeline uses it.

## Windows (Authenticode)

Needed (from Xenon, not in the repo):

- An Authenticode signing identity: an **Azure Trusted Signing** account and
  certificate profile (recommended), or an EV/OV code-signing certificate held
  in an HSM/Key Vault. Public-trust certificates are required for SmartScreen
  reputation; an internal enterprise CA certificate is acceptable only if every
  managed device trusts that CA and your application-control policy allows it.
- A service principal (client id, tenant id, secret or federated credential)
  allowed to sign with that profile.

How the pipeline uses it:

- GitHub: `release.yml` (main only) calls `build.yml` with `sign-binaries: true`
  inside the `release-signing` environment. `build.yml` writes
  `src-tauri/tauri.signing.conf.json` with
  `bundle.windows.signCommand = trusted-signing-cli -e <endpoint> -a <account> -c <profile> -d Typist %1`,
  so Tauri signs `typist.exe` **before** packaging and then the MSI/NSIS
  installers. Endpoint, account and profile are environment _variables_
  (`AZURE_TRUSTED_SIGNING_ENDPOINT`, `AZURE_TRUSTED_SIGNING_ACCOUNT`,
  `AZURE_TRUSTED_SIGNING_CERT_PROFILE`); credentials are environment secrets
  (`AZURE_CLIENT_ID`, `AZURE_TENANT_ID`, `AZURE_CLIENT_SECRET`). If any is
  missing the signed build fails rather than producing unsigned output.
- Azure DevOps: `deploy/azure-pipelines/windows-release.yml` is a template for
  the same flow (approval-gated `typist-release-signing` environment, variable
  group linked to Key Vault). It is not registered and has not been run.
- Local builds: `scripts/build-windows.ps1 -ExtraConfig <signing config>` can
  apply the same signCommand on a trusted build PC that has the signing
  credentials. Do not sign builds of uncommitted or unreviewed code.

Verify every release: `Get-AuthenticodeSignature` = `Valid` for `typist.exe`
(after install), the MSI and the NSIS installer, and the signer is the expected
publisher. Do not bypass SmartScreen or application control for unsigned
builds.

## macOS (Developer ID + notarisation)

`tauri.conf.json` still names the upstream author's Developer ID
(`Developer ID Application: Joao Almeida (XRSR8PAUHE)`). For a Xenon build you
need your own **Developer ID Application** certificate, Apple team id and an
app-specific password or App Store Connect API key for notarisation. Supply
them as the `APPLE_*` secrets of the `release-signing` environment and set
`APPLE_SIGNING_IDENTITY` (the workflow derives it from the imported
certificate). The hardened runtime and `Entitlements.plist` (microphone and
audio input only) are already configured. Verify with
`codesign --verify --deep --strict --verbose=2 Typist.app` and
`spctl -a -vvv -t install Typist.dmg`; `xcrun stapler validate` for the
notarisation ticket.

## Updater signing

The updater endpoint in `tauri.conf.json` is the public `joaoha/Typist`
GitHub releases feed, and its public key belongs to whoever holds that
project's `TAURI_SIGNING_PRIVATE_KEY` (not verified in this review); neither
is controlled by Xenon. Managed deployments
should set `DisableUpdateChecks` and update through Intune. If Xenon ever
operates its own update channel, generate its own updater key pair and
endpoint; never reuse the upstream key.

## Provenance

- Release artifacts get an SLSA build-provenance attestation
  (`actions/attest-build-provenance`) and a `SHA256SUMS.txt` in the draft
  release. Verify with `gh attestation verify <file> --repo <owner>/<repo>`.
- Local builds write `SHA256SUMS.txt` and `BUILDINFO.txt` (commit, version,
  signed state).
- Third-party GitHub Actions are pinned to commit SHAs and checked by
  `scripts/check-workflow-security.ts`.
- Remaining unpinned build inputs (documented, not yet fixed): the ONNX
  Runtime archive downloaded from `blob.handy.computer` on Intel macOS and
  Ubuntu 22.04 builds (no published checksum to pin), the `continuous`
  `appimagetool` used for AppImage repacking, and the Vulkan SDK downloads.
  Pin their hashes once an authoritative source for the hashes is agreed.

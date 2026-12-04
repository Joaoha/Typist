# Code signing and build provenance

Windows builds for Xenon's managed devices are signed with **Xenon's internal
code-signing certificate**. macOS builds are not signed yet. Nothing in this
repository contains a key or certificate secret.

## Windows (Authenticode, internal certificate)

Typist is distributed only to Xenon-managed devices, so Xenon vouches for it
itself rather than through a public certificate authority. Managed devices
trust the certificate through Intune; unmanaged Windows PCs still show an
"unknown publisher" warning, which is intended.

| Item               | Value                                                                                                  |
| ------------------ | ------------------------------------------------------------------------------------------------------ |
| Certificate        | `typist-codesign` in Key Vault `kv-typist-sign-aue` (rg-typist-signing-prod, Sponsorship subscription) |
| Subject            | `CN=Xenon Systems Internal Code Signing, O=XENON SYSTEMS PTY LTD, L=Springvale, S=Victoria, C=AU`      |
| Thumbprint (SHA-1) | `3104971B1E9B548B630905BBDF78499B68290BC0`                                                             |
| Key                | RSA 3072, HSM-protected, **non-exportable**: signing happens inside Key Vault                          |
| Usage              | Code Signing EKU only, `CA:FALSE` (cannot issue other certificates)                                    |
| Validity           | 11 Nov 2026 to 11 Nov 2029; Key Vault emails the contacts 90 days before expiry                        |

Who can sign:

- Only managed identity `id-typist-signing-pipeline`, which holds Key Vault
  Crypto User and Certificate User on that vault and nothing else (plus Reader
  on its resource group so the Azure CLI can sign in).
- It is reachable only through the Azure DevOps service connection
  `typist-codesign` (workload identity federation, no secret). The connection
  is authorised for pipeline `typist-windows-release` only and carries the
  same checks as the `typist-release-signing` environment: Luke Williams'
  approval and branch control (`typist-main` only).

How the pipeline signs (`deploy/azure-pipelines/windows-release.yml`, run
with `sign: true`):

1. AzureSignTool 7.0.1 is installed from NuGet at a pinned version.
2. `src-tauri/tauri.signing.conf.json` sets `bundle.windows.signCommand` to
   AzureSignTool with `-kvm`, so Tauri signs `typist.exe` before packaging and
   then the MSI and NSIS installers. Signatures are SHA-256 and timestamped by
   DigiCert's RFC 3161 service, so they stay valid after the certificate
   expires.
3. The job fails unless every installer and the `typist.exe` inside the MSI is
   `Valid`, timestamped and signed by the pinned thumbprint.
4. The `typist-signed` artifact holds the installers, `SHA256SUMS.txt`,
   `BUILDINFO.txt` and the public certificate.

Device trust is delivered by the compliance-as-code entry
`intune-typist-codesign-trust`, which places the public certificate in the
LocalMachine Trusted Root and Trusted Publishers stores. Application control
(`intune-wdac-windows-enforce`) trusts apps installed through Intune as a
managed installer, so Typist needs no extra rule there.

Rotating or revoking: create a new certificate version, update
`SIGN_THUMBPRINT` in the pipeline and the trust profile together, and remove
the old thumbprint from devices. If the key were ever misused, remove the
trust profile first: anything signed with it is trusted on every managed PC.

Verify every release: `Get-AuthenticodeSignature` = `Valid` with signer
thumbprint `3104971B…0BC0` for `typist.exe` (after install), the MSI and the
NSIS installer. Do not bypass SmartScreen or application control for unsigned
builds.

### Microsoft Artifact Signing (on hold)

A public Artifact Signing account (`typistsigning`) and identity validation
for XENON SYSTEMS PTY LTD were also set up, for the case where Typist must be
trusted outside Xenon. It is not used by the pipeline. Its certificates rotate
daily, which also makes it unsuitable for Office macro signing.

### GitHub workflows

`release.yml` / `build.yml` on GitHub still describe the upstream
`trusted-signing-cli` flow and are not used for Xenon releases.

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

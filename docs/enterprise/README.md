# Typist for managed (enterprise) deployment

Start here. Typist is a local dictation app: speech recognition runs on the
device. Optional "AI post-processing" can send transcripts to a cloud or local
LLM provider; it is **off by default** and can be forced off by policy.

| Topic                                                                                                                       | Document                                                                 |
| --------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ |
| Policy keys, locations (Windows/macOS/Linux), precedence, offline-only baseline                                             | [managed-policy.md](managed-policy.md)                                   |
| Windows: build, Intune Win32 app, detection, requirements, supersedence, rollback, prerequisites, uninstall vs data removal | [intune-windows.md](intune-windows.md)                                   |
| macOS: signing, notarisation, Intune, TCC permissions                                                                       | [macos.md](macos.md)                                                     |
| Model pre-staging, pinned hashes, licences                                                                                  | [model-prestaging.md](model-prestaging.md)                               |
| Stored data, disk encryption expectations, residual risks                                                                   | [data-protection.md](data-protection.md)                                 |
| Code signing and build provenance                                                                                           | [signing-and-provenance.md](signing-and-provenance.md)                   |
| Security remediation record (October 2026 review)                                                                           | [../security/remediation-2026-10.md](../security/remediation-2026-10.md) |
| CI trust boundary                                                                                                           | [../security/ci.md](../security/ci.md)                                   |
| Dependency audit                                                                                                            | [../security/dependency-audit.md](../security/dependency-audit.md)       |

Deployment assets live in [`deploy/`](../../deploy): Intune scripts
(`deploy/windows/intune`), ADMX/ADML and `.reg` policy
(`deploy/windows/policy`), macOS profiles (`deploy/macos`), a Linux policy
example and an Azure Pipelines template.

## Readiness (honest summary)

Typist is **not yet ready for production deployment**. The code-level
security fixes and the deployment tooling are in place and unit-tested on
Linux, but:

- no signed Windows or macOS build exists (certificate / Trusted Signing
  account and protected pipeline needed);
- nothing has been installed or run on a managed Windows or macOS device;
- the Azure DevOps copy of the repository has no CI pipeline yet;
- no Intune app, configuration profile or assignment has been created.

A pilot can start once a signed build exists: import the ADMX, assign the
offline-only policy to a pilot group, deploy the Win32 app to a few devices
and run the device test checklist in
[intune-windows.md](intune-windows.md#readiness-and-blockers).

Typist is a fork of [Handy](https://github.com/cjpais/Handy), MIT-licensed
(see [LICENSE](../../LICENSE)); keep the licence notice with any
redistribution.

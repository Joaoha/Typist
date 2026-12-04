# CI trust boundary

Finding (October 2026 review): `PR Test Build` let a maintainer build any PR's
merge ref with `sign-binaries: true` and `secrets: inherit`, so code from an
untrusted PR ran in a job holding the Apple, Azure and updater signing
secrets. Opening a PR alone did not trigger it; a maintainer had to dispatch
the workflow.

## Rules now enforced

| Workflow                                                          | Code it builds                                      | Signing                               | Secrets                       | Token                                                                               |
| ----------------------------------------------------------------- | --------------------------------------------------- | ------------------------------------- | ----------------------------- | ----------------------------------------------------------------------------------- |
| `pr-test-build.yml`                                               | PR merge ref (untrusted)                            | No                                    | None                          | `contents: read` (comment job: `pull-requests: write`, never runs PR code)          |
| `build-test.yml`                                                  | Any ref a maintainer picks                          | No                                    | None                          | read                                                                                |
| `main-build.yml`                                                  | `main`                                              | No                                    | None                          | read                                                                                |
| `windows-build.yml`                                               | dispatching ref                                     | No                                    | None                          | build read; separate publish job `contents: write`                                  |
| `release.yml`                                                     | `main` only (`if: github.ref == 'refs/heads/main'`) | Yes, in environment `release-signing` | Passed explicitly, one by one | build read; publish job `contents: write`, `id-token: write`, `attestations: write` |
| `test.yml`, `code-quality.yml`, `playwright.yml`, `nix-check.yml` | PRs/main                                            | No                                    | None                          | read                                                                                |

`build.yml` additionally refuses to sign when the build is for another
repository, a ref other than the triggering one, or anything but `main` / a
`v*` tag, and fails closed when Windows Trusted Signing is not fully
configured. Publishing (draft release upload, SHA256SUMS, SLSA provenance
attestation) is a separate job that only handles built artifacts.

All third-party actions are pinned to full commit SHAs (version noted in a
comment). `scripts/check-workflow-security.ts` (run in `code-quality.yml`)
fails CI on `secrets: inherit`, unpinned actions, signing outside
`release.yml`, or removal of the guards.

## Repository settings needed (GitHub, administrator)

These are settings, not code, and were **not** changed as part of this work:

1. Create environment `release-signing` with required reviewers and a
   deployment branch rule allowing `main` only. Move the signing secrets
   (`APPLE_*`, `AZURE_*`, `TAURI_SIGNING_*`) from repository secrets into it,
   and add the variables `AZURE_TRUSTED_SIGNING_ENDPOINT`,
   `AZURE_TRUSTED_SIGNING_ACCOUNT`, `AZURE_TRUSTED_SIGNING_CERT_PROFILE`.
2. Protect `main` (reviews required, no force push) so "main only" means
   reviewed code.
3. Settings > Actions: "Require approval for all outside collaborators" for
   fork PR workflows; default workflow token permissions read-only.

## Azure DevOps

The Xenon copy lives in Azure Repos (`dev.azure.com/xenonsystems/typist`),
where these GitHub workflows **do not run**. `deploy/azure-pipelines/windows-release.yml`
is a template with the same boundary (unsigned validation stage for any
branch; approval-gated, main-only signing stage). Registering it, creating the
`typist-release-signing` environment with approvals and branch checks, the
variable group (linked to Key Vault) and the signing service connection needs
an Azure DevOps administrator and has not been done. Until then there is no CI
on the Azure copy: tests and builds must be run by hand (see
[remediation-2026-10.md](remediation-2026-10.md) for what was run).

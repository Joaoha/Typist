# Security remediation record: October 2026 review

Scope: findings from the Typist source security and Intune readiness review
(release source `45a815b`, current `c2352a9`; application code identical).
Each finding was re-checked against the working tree before it was changed.
Status key: **Fixed** (code changed, regression tests), **Mitigated**
(reduced, with a stated residual), **Blocked** (needs an external dependency).

Tests referenced below are Rust unit tests in `src-tauri`.

## Verification performed (and its limits)

All commands ran on Linux x86_64 (Debian 12 container, Rust 1.99 stable) in a
scratch copy of `src-tauri`, on the final code state `88106bf` (later commits change documentation only).

| Check              | Command                                                    | Result                                                                          |
| ------------------ | ---------------------------------------------------------- | ------------------------------------------------------------------------------- |
| Unit tests (Linux) | `cargo test`                                               | **144 passed, 0 failed**; also from a clean `git archive HEAD` checkout         |
| Windows type-check | `cargo check --target x86_64-pc-windows-gnu --lib --tests` | Passes (found and led to fixing the Tauri 2.12 HWND incompatibility, `069fc0a`) |
| macOS type-check   | `cargo check --target aarch64-apple-darwin --lib --tests`  | Passes                                                                          |
| Lock file          | `cargo fetch --locked`                                     | Passes                                                                          |

Build adjustments for this environment, so results apply only to what they
exercise:

- The CI mock transcription engine replaced `managers/transcription.rs` and
  `transcribe-rs` was removed, exactly as `.github/workflows/test.yml` does:
  no whisper.cpp, ONNX, Vulkan or Metal code was built and no real speech
  inference ran.
- `vad-rs` was replaced by a local stub because its prebuilt ONNX Runtime needs
  glibc 2.38 (the container has 2.36): voice activity detection was not
  exercised.
- C/C++ code was compiled with `zig cc` (Linux GTK/WebKit libraries from a
  Debian 12 sysroot); for the Windows check a stub `windres` emitted empty
  resource objects.

Cross-target checks are **type-checks only**: nothing was linked, signed,
installed or run on Windows or macOS; the Windows check used the GNU target,
not MSVC, which release builds use; the macOS Swift/Apple Intelligence bridge
was not built for real. Native builds, runtime behaviour (keychain backends,
registry and managed-preferences reading, webview CSP, audio playback) and
installer tests remain unverified until run on real devices or in
platform CI.

### Native CI on Azure DevOps (hosted agents)

Pipelines in `xenonsystems/typist` (no secrets; signing stage not enabled):

| Run  | Pipeline                                                                                              | Commit    | Result                                                                                                                                                                                                                                                                                                                                                                                                                 |
| ---- | ----------------------------------------------------------------------------------------------------- | --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2345 | `typist-ci` (`deploy/azure-pipelines/ci.yml`)                                                         | `5c72b0c` | Frontend (`bun install --frozen-lockfile`, `tsc --noEmit`, ESLint, workflow guard): passed. `cargo test` natively, mock transcription engine and real `vad-rs`: **Linux (ubuntu-24.04) 144 passed, Windows (windows-2022, MSVC) 142 passed, macOS (macos-14, Intel x86_64) 146 passed**, 0 failed (counts differ by platform-specific tests).                                                                          |
| 2346 | `typist-windows-release` (`deploy/azure-pipelines/windows-release.yml`, `-Enterprise -Version 1.0.1`) | `5c72b0c` | Full native Windows x64 release build (whisper.cpp + Vulkan, MSVC, about 28 minutes) and bundling: passed. **Unsigned** artifacts below.                                                                                                                                                                                                                                                                               |
| 2367 | `typist-windows-release` (`-Enterprise -Version 1.0.2`)                                               | `b582619` | Native release build with the Khronos Vulkan loader bundled next to `typist.exe`: passed. **Unsigned** `Typist_1.0.2_x64_en-US.msi` (45412352 bytes, SHA-256 `3d7af964fe3d2b2e6da00e1f344701a460255c3fac0faedb23089ae39b288076`) and `Typist_1.0.2_x64-setup.exe` (18516646 bytes, SHA-256 `4e36cfbd1a1a0579f3ca194a549e8c1dcafc01e4672ab77134ff3a9341f374d6`); both match the build's `SHA256SUMS.txt`.               |
| 2376 | `typist-windows-install-test` (`deploy/azure-pipelines/windows-install-test.yml`) against run 2367    | `b582619` | All 11 steps passed on a GPU-less hosted Windows agent: checksums, requirements script (32-bit host), detection before and after install (version and signature rules), install from 32-bit host, files and offline policy in the 64-bit registry view, bundled `vulkan-1.dll`, hidden app start logging the managed policy at Info only, uninstall keeping user data, and data removal as a dry run unless `-Delete`. |

Unsigned enterprise artifacts from run 2346 (checksums match the build's own
`SHA256SUMS.txt`; `BUILDINFO.txt` records commit `5c72b0c`, version 1.0.1,
enterprise true, signed false):

| File                         | Size (bytes) | SHA-256                                                            |
| ---------------------------- | ------------ | ------------------------------------------------------------------ |
| `Typist_1.0.1_x64_en-US.msi` | 44982272     | `0fd4319d46d6fbf69ec3b20576e2e9b9878a25520c467fb415520647f7837704` |
| `Typist_1.0.1_x64-setup.exe` | 18172324     | `96e84f5b62aa56b3f83d3466ce5e2ee041c2d171de5ca569563800a7a002ea72` |

Native CI found and fixed two more problems that the Linux-only checks could
not: the Intel macOS agent needs the Intel ONNX Runtime archive (`5eeb782`),
and the custom NSIS template needed rebasing on the Tauri CLI 2.12.4 template
(`5c72b0c`). The install test also found that `typist.exe` could not start at all
(`0xC0000135`) on a machine without a Vulkan driver (VMs, Azure Virtual
Desktop, basic display drivers); the Windows build now bundles the
hash-verified Khronos loader (`b582619`). Still not done natively: interactive
use on a device (microphone, standard user, dictation), the arm64 macOS build, the real macOS Swift bridge in a release
bundle, signing, and real speech inference in tests.

An independent review of the full diff reported 13 findings (one high: a
source file hidden by `.gitignore`; one high: CI caches shared between
untrusted and signed builds). All were fixed in `d3c8d10`, `768e400`, `0f4a138` and `88106bf`; see
the commit messages for details. The Windows type-check separately found a
Tauri 2.12 incompatibility, fixed in `069fc0a`.

## 1. Sensitive content in logs: **Fixed**

Reproduced: default file level was Debug (`settings.rs`, `lib.rs`);
`managers/transcription.rs` logged every transcript at **Info**
(`Transcription result: {text}`), `actions.rs` logged it again at Debug,
`settings.rs` logged the full settings (prompts, vocabulary, corrections),
provider error bodies were placed in error strings that were then logged,
and failed external paste scripts' stdout/stderr (which may echo the
transcript) were logged.

Changes: default level Info, with a one-time migration of installs still on
the old Debug default (`migrate_defaults`); transcript, settings and script
output logged by size only (`security::redact::describe_text`); provider
errors are content-free (`ProviderError`, body discarded unread); serde
errors logged by category only; `MaxLogLevel` / `DisableDebugMode` policy
caps `--debug` too.

Evidence: `security::leak_tests::*` run a fake provider on loopback and
capture every log record: provider 500/401 bodies, the transcript, the prompt,
the vocabulary and the API key appear in neither error strings nor logs, on
failure and success paths. Reintroducing a body log line makes four of them
fail (checked). Also `settings::tests::default_log_level_is_info_and_old_debug_default_migrates`,
`settings_debug_output_has_no_user_content`, `security::redact::tests::*`.

## 2. API keys in plaintext settings and the webview: **Fixed**

Reproduced: `post_process_api_keys` was serialised into `settings_store.json`
and returned by `get_app_settings` to the frontend.

Changes: keys live in the OS credential store (`keyring` 4: Windows Credential
Manager, macOS Keychain, Linux Secret Service), stored with the canonical
origin they were entered for (`security::secret_store`). The webview gets only
`get_post_process_api_key_status` (set / bound elsewhere / migration pending /
store unavailable); `get_app_settings` blanks keys. Legacy plaintext keys are
migrated at start-up: written, read back and compared, and only then removed
from the settings file. If the store fails, the plaintext copy is kept (not
lost) but **not used** (the gate refuses it) and the UI says migration is
pending. Unparseable settings files keep their legacy keys instead of being
reset away. Saving a key when the store is unavailable fails with an error;
nothing is written to the settings file.

Evidence: `security::secret_store::tests::*` (set/change/delete, origin
binding, store failures, corrupt reads, migration success, migration failure
keeps the key, existing secure key preferred), `settings::tests::frontend_copy_never_contains_api_keys`,
`unparseable_settings_keep_legacy_keys`, `security::external_gate::tests::hosted_provider_requires_a_secure_key`
(plaintext pending key refused), `credential_store_failure_fails_closed`.

Not verified at runtime: the real keyring backends (Windows Credential
Manager and macOS Keychain code type-checks; the Linux test environment has
no Secret Service, so tests use an in-memory backend).

## 3. Post-processing reachable while "off"; no enforced policy: **Fixed**

Reproduced: turning AI cleanup off only unregistered its shortcut;
`--toggle-post-process`, `SIGUSR1` and history retry of an entry recorded with
post-processing still called the provider, and model listing sent the key.

Changes: one gate, `security::external_gate::authorize_external_request`,
returns the only value `llm_client` accepts (`ExternalRequest`), so every
HTTP call (inference and model discovery, from any entry point) checks:
post-processing enabled (default off), managed policy (offline-only,
provider allow-list, custom endpoint), URL policy and an origin-bound key.
On-device Apple Intelligence goes through `check_processing_allowed`.
Managed policy (`security::managed_policy`): Windows `HKLM`/`HKCU\SOFTWARE\Policies\Typist`,
macOS managed preferences `com.joao.typist`, Linux `/etc/typist/policy.json`
(root-owned). Precedence policy > CLI > user settings > defaults; missing
policy = unmanaged; invalid or unreadable = fail closed. Settings commands
refuse values the policy forbids. Documented in
`docs/enterprise/managed-policy.md`.

Evidence: `security::leak_tests::disabled_or_offline_pipeline_sends_nothing`
(the shared pipeline used by shortcut, CLI/signal and retry sends no request
when disabled, offline-only or invalid policy), `security::external_gate::tests::*`
(default off, offline blocks every HTTP provider for inference and discovery,
invalid policy fails closed, allow-list, custom endpoint), `security::managed_policy::tests::*`
(missing, valid, invalid, unreadable, unknown keys, CLI cap, JSON parsing,
Linux file ownership, shipped templates).

## 4. Insecure custom provider URLs and key forwarding: **Fixed**

Reproduced: any `http://` URL accepted; changing the custom URL kept the key;
model refresh sent the key to the new URL; redirects followed by default.

Changes: `security::url_policy` requires HTTPS, or plain HTTP only to
`localhost` / `127.0.0.0/8` / `::1` (not `*.localhost`); rejects embedded
credentials, query strings, fragments and non-HTTP schemes; derives request
URLs that cannot leave the origin. The stored base URL is canonical. Changing
the origin deletes the stored key, and the gate independently refuses a key
bound to a different origin. HTTP clients never follow redirects and have
timeouts; sensitive headers are marked sensitive.

Evidence: `security::url_policy::tests::*`, `security::external_gate::tests::insecure_custom_url_is_refused_for_inference_and_discovery`,
`key_is_not_forwarded_after_url_change`, `security::leak_tests::redirects_are_not_followed_and_do_not_forward_the_key`
(307 on model discovery and 302 on inference: the redirect target receives
no connection).

## 5. Unreliable retention and orphaned recordings: **Fixed**

Reproduced: expiry ran only after saving an entry or changing retention
settings; a failed WAV deletion was logged and the row deleted anyway,
leaving an untracked file; names from the database were joined unchecked.

Changes: retention runs at start-up and hourly (`start_retention_worker`);
row deletion and queueing of the file happen in one transaction
(`pending_file_deletions`, new migration); queued deletions are retried with
attempt counts; orphan reconciliation deletes only direct, regular,
non-symlink files in the recordings folder whose names match the app's own
pattern, that no row references and that are older than 30 minutes, and never
when retention is "keep forever"; every name is validated
(`security::recording_paths`) before any path is built, including playback
paths requested by the webview. Policy can force retention and cap the count.

Evidence: `managers::history::tests::*` (count and time retention, saved
entries kept, tighter limit applied, locked file queued then retried,
missing file, traversal names never delete outside the folder, symlinked
orphan not followed, young/foreign/referenced files kept, "never" keeps
everything), `security::recording_paths::tests::*`. All file tests use
temporary directories only; no real user data was touched.

## 6. CSP disabled and global asset scope: **Fixed** (hardening)

Reproduced: `csp: null`; asset protocol scope `**`; fs scope
`$APPDATA/**`; unused `fs:allow-resource-read-recursive`.
No remote injection or code-execution path was demonstrated in the review;
this is defence in depth, not a fix for a proven exploit.

Changes: restrictive CSP (`default-src 'self'`, `script-src 'self'`,
`object-src 'none'`, `base-uri 'none'`, `frame-ancestors 'none'`,
`form-action 'none'`, IPC and asset origins only; `style-src` allows inline
styles and is excluded from Tauri's nonce injection for library-injected
styles); `devCsp` for the Vite dev server; asset and fs scopes limited to
`$APPDATA/recordings/*` plus the exact runtime recordings folder
(non-recursive, covers portable mode); `fs:allow-read-file` only; window
navigation limited to the app origin (`security::webview::is_allowed_navigation`,
exact `tauri.localhost`, no prefix match).

Evidence: `security::webview::tests::*` (navigation allow/deny including
look-alike hosts; config tests on `tauri.conf.json` and capabilities). Not
verified: rendering and audio playback in a real webview on each OS.

## 7. Untrusted PR code with signing secrets in CI: **Fixed** (code); settings **Blocked**

See `docs/security/ci.md`. Untrusted builds are unsigned with no secrets;
signing only from `main` in the `release-signing` environment with explicit
secrets; guard step; separate publish job with SHA256SUMS and SLSA
provenance; all actions SHA-pinned; `scripts/check-workflow-security.ts` in
CI (it flags all three problems in the old `pr-test-build.yml`).
`actionlint` 1.7.12: no findings.

Blocked: creating the GitHub `release-signing` environment and branch rules,
and registering the Azure Pipelines template, need repository administrators.
The Azure DevOps copy currently has no CI at all.

## 8. Vulnerable dependencies: **Fixed / Mitigated**

See `docs/security/dependency-audit.md`. OSV: 52 affected package-versions
(118 matches) before, 11 (14 matches) after. Tauri 2.12.5 fixes
GHSA-7gmj-67g7-phm9; rustls/webpki, tar, openssl and the npm tooling are on
patched releases; unused zod and plugin-sql removed. Remaining: zip via the
updater (mitigated by minisign verification and the `DisableUpdateChecks`
policy), Linux-only GTK3 notices, unmaintained-crate notices and a dev-only
yaml. Model download HTTPS and pinned SHA-256 retained and now tested.
Windows and macOS: native CI tests pass (run 2345) and an unsigned native Windows release build succeeds (run 2346); installed-app runtime not verified (see "Verification performed").

## Enterprise readiness

See `docs/enterprise/README.md`. Prepared: managed policy and templates,
model pre-staging with hashes and licences, uniquely versioned per-machine
Windows packaging, Intune install/uninstall/detection/requirements scripts,
supersedence and rollback guidance, prerequisites, separate data/credential
removal, signing and provenance design, data protection guidance.

Blocked, and therefore **not production ready**:

- Code-signing identity (Azure Trusted Signing or certificate) and Apple
  Developer ID: needed for any managed deployment.
- Windows and macOS device testing of the app and every deployment script.
- Repository administrator actions (GitHub environment, Azure pipeline).
- Intune app, policy profile and assignments (not created; need approval).

# Managed policy

Typist reads an administrator policy once at start-up. Policy values override
user settings, the settings UI and command-line flags. Restart Typist (or sign
out and back in) for a policy change to take effect.

Implementation: `src-tauri/src/security/managed_policy.rs`.

## Precedence

Highest first:

1. **Managed policy** (this document)
2. **Command-line flags** (`--debug`, `--start-hidden`, `--no-tray` and so on).
   They are runtime-only and are capped by policy: for example `--debug` cannot
   raise logging above `MaxLogLevel` and is ignored when `DisableDebugMode` is set.
3. **User settings** (settings UI, stored in `settings_store.json`)
4. **Built-in defaults** (external AI processing is **off** by default)

A user can always make a setting _more_ restrictive than policy (turn
post-processing off, keep fewer history entries). They cannot make it less
restrictive.

## Where policy is read from

| Platform | Location                                                                                                                                                                                 | Notes                                                                                                                                                                          |
| -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Windows  | `HKLM\SOFTWARE\Policies\Typist`, then `HKCU\SOFTWARE\Policies\Typist`                                                                                                                    | Both hives are writable only by administrators / Group Policy / MDM. A value in HKLM overrides the same value in HKCU. Value names are case-insensitive. 64-bit registry view. |
| macOS    | Managed preferences for domain `com.joao.typist`: `/Library/Managed Preferences/com.joao.typist.plist` (computer) and `/Library/Managed Preferences/<user>/com.joao.typist.plist` (user) | Delivered by an MDM configuration profile. Files not owned by root are ignored. Computer-level values override user-level ones.                                                |
| Linux    | `/etc/typist/policy.json`                                                                                                                                                                | Must be owned by root and not group- or world-writable, otherwise the policy is treated as invalid (fail closed).                                                              |

## Keys

| Key                           | Type (Windows / macOS / JSON)                                      | Effect                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| ----------------------------- | ------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `DisableExternalProcessing`   | DWORD 0/1 / Boolean / boolean                                      | **Offline only.** No transcript is ever sent to an HTTP post-processing provider, hosted or local (loopback servers count, because a local proxy can forward anywhere). Applies to every entry point: shortcut, `--toggle-post-process`, `SIGUSR1`, history retry and model listing. Speech recognition is always local. On-device Apple Intelligence is not external and stays available unless excluded by `AllowedPostProcessProviders`. |
| `AllowedPostProcessProviders` | REG_MULTI_SZ (or comma-separated REG_SZ) / Array of String / array | Only these provider ids may be used: `openai`, `anthropic`, `openrouter`, `groq`, `cerebras`, `zai`, `bedrock_mantle`, `custom`, `apple_intelligence`. An empty list allows none.                                                                                                                                                                                                                                                           |
| `AllowCustomProviderEndpoint` | DWORD 0/1 / Boolean / boolean                                      | `0` blocks the user-defined "Custom" provider (whose URL the user controls). Default: allowed.                                                                                                                                                                                                                                                                                                                                              |
| `DisableUpdateChecks`         | DWORD 0/1 / Boolean / boolean                                      | `1` stops the built-in updater from loading at all. **Set this for managed fleets**: the built-in updater points at the public `joaoha/Typist` GitHub releases (`tauri.conf.json`), not a Xenon-controlled channel.                                                                                                                                                                                                                         |
| `DisableModelDownloads`       | DWORD 0/1 / Boolean / boolean                                      | `1` blocks downloading speech models. Pre-staged models are still installed (see [model-prestaging.md](model-prestaging.md)).                                                                                                                                                                                                                                                                                                               |
| `RecordingRetention`          | REG_SZ / String / string                                           | Forces retention: `days3`, `weeks2`, `months3`, `preserve_limit` (keep the newest `MaxHistoryEntries`) or `never`. Users cannot change it while set.                                                                                                                                                                                                                                                                                        |
| `MaxHistoryEntries`           | DWORD / Integer / integer (0 to 100000)                            | Upper limit for kept unsaved history entries, applied in every retention mode (including time-based and `never`). Starred entries are never removed.                                                                                                                                                                                                                                                                                        |
| `MaxLogLevel`                 | REG_SZ / String / string                                           | Cap on log verbosity: `error`, `warn`, `info`, `debug`, `trace`. Logs never contain transcripts, prompts, vocabulary, API keys or provider response bodies at any level.                                                                                                                                                                                                                                                                    |
| `DisableDebugMode`            | DWORD 0/1 / Boolean / boolean                                      | `1` prevents debug mode (UI toggle and `--debug`).                                                                                                                                                                                                                                                                                                                                                                                          |
| `ForceLaunchAtLogin`          | DWORD 0/1 / Boolean / boolean                                      | `1` starts Typist hidden in the tray at every login and locks "Launch on Startup" on, so the shortcut works without opening the app.                                                                                                                                                                                                                                                                                                        |

Unknown keys are ignored and logged, so newer templates do not break older
app versions.

## Failure semantics

| Situation                                                                                                           | Result                                                                                                                                                                                                                                                                                                                                          |
| ------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| No policy key / file                                                                                                | Not managed: user settings apply.                                                                                                                                                                                                                                                                                                               |
| Policy present and valid                                                                                            | Values enforced as above.                                                                                                                                                                                                                                                                                                                       |
| Policy present but unreadable or invalid (wrong type, unknown enum value, out-of-range number, insecure Linux file) | **Fail closed**: external processing disabled, no providers allowed, custom endpoint blocked, update checks and model downloads disabled, logging capped at `info`, debug mode disabled. The post-processing settings page tells the user the policy could not be read. Retention is _not_ changed (an invalid policy never triggers deletion). |

The UI shows a notice when offline-only or an invalid policy is in force
(`get_managed_policy` command).

## Templates

| File                                                      | Use                                                                                                                                                     |
| --------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `deploy/windows/policy/Typist.admx` + `en-US/Typist.adml` | Intune: Devices > Configuration > Import ADMX, then create an "Imported Administrative templates" profile. Also usable in a Group Policy Central Store. |
| `deploy/windows/policy/typist-offline-only.reg`           | Lab testing or estates without ADMX ingestion.                                                                                                          |
| `deploy/macos/com.joao.typist.offline-only.mobileconfig`  | Custom configuration profile (Intune macOS: Templates > Custom).                                                                                        |
| `deploy/macos/com.joao.typist.plist`                      | Intune macOS "Preference file" profile, domain `com.joao.typist`.                                                                                       |
| `deploy/linux/policy.example.json`                        | Copy to `/etc/typist/policy.json` (root:root, mode 0644).                                                                                               |

All templates are parsed by the unit test
`security::managed_policy::tests::shipped_policy_templates_are_valid`, so they
stay in step with the code.

### Recommended offline-only baseline

```
DisableExternalProcessing   = 1
AllowCustomProviderEndpoint = 0
DisableUpdateChecks         = 1
DisableModelDownloads       = 1      (with models pre-staged)
RecordingRetention          = days3  (or your records policy)
MaxLogLevel                 = info
DisableDebugMode            = 1
ForceLaunchAtLogin          = 1
```

## Verifying on a device

- Windows: `reg query HKLM\SOFTWARE\Policies\Typist`, then start Typist and open
  Settings > Post-processing: the offline-only notice should appear.
- macOS: `sudo defaults read "/Library/Managed Preferences/com.joao.typist"`.
- Log file (Info level): one line `Managed policy active (source: ..., offline-only: true, invalid: false)`.

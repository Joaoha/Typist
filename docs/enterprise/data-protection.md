# Data protection: what Typist stores, and residual risks

Typist has **no application-level encryption** of its local data. It relies on
operating-system protections: per-user profile permissions, the OS credential
store for API keys and full-disk encryption. This page says what that does and
does not cover.

## What is stored

| Data                                                                     | Location (Windows / macOS)                                                                                 | Protection                                                                                                                                                                                                                                                               |
| ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Recordings (WAV) and transcripts (original, post-processed, prompt used) | `%APPDATA%\com.joao.typist\recordings`, `history.db` / `~/Library/Application Support/com.joao.typist/...` | Plain files in the user profile. Retention expires them (default: keep the newest 5 unsaved entries; set `RecordingRetention` by policy). Starred ("saved") entries are kept until the user removes them.                                                                |
| Settings, custom vocabulary, correction phrases, prompts                 | `settings_store.json` (same folder)                                                                        | Plain JSON. **No API keys** (moved to the credential store).                                                                                                                                                                                                             |
| Provider API keys                                                        | Windows Credential Manager / macOS Keychain / Secret Service, service `com.joao.typist`                    | Encrypted by the OS for the user; bound to the provider URL they were entered for. On Windows the keyring crate's default _Enterprise_ persistence lets the credential roam with roaming profiles; exclude it or avoid roaming profiles if keys must stay on the device. |
| Speech models                                                            | `models` folder (same)                                                                                     | Not sensitive.                                                                                                                                                                                                                                                           |
| Logs                                                                     | `%LOCALAPPDATA%\com.joao.typist\logs` / `~/Library/Logs/com.joao.typist`                                   | Info level by default; no transcripts, prompts, vocabulary, keys or provider responses at any level.                                                                                                                                                                     |
| WebView cache                                                            | `%LOCALAPPDATA%\com.joao.typist\EBWebView`                                                                 | UI assets only.                                                                                                                                                                                                                                                          |
| Clipboard                                                                | System clipboard                                                                                           | Pasting uses the clipboard briefly (restored afterwards unless "copy to clipboard" is chosen); clipboard history or sync tools may capture it.                                                                                                                           |

## Expectations for managed devices

- **Full-disk encryption is required**: BitLocker (Windows) or FileVault
  (macOS), enforced by Intune compliance. It protects data at rest when a
  device is lost or powered off.
- Set `RecordingRetention` (for example `days3`) and `MaxHistoryEntries` to
  the shortest period your records policy allows.
- Prefer `DisableExternalProcessing` unless a reviewed provider and data
  processing agreement exist; dictated text then never leaves the device.
- Exclude `%APPDATA%\com.joao.typist` from roaming-profile or folder-sync
  tools if dictation content must stay on the device.

## Residual risks (not solved by disk encryption)

- Anything running as the signed-in user (malware, scripts, other apps) can
  read recordings and transcripts while the device is unlocked, and can ask
  the credential store for the user's API keys.
- Local administrators and backup tools can read the profile.
- With Windows roaming profiles, saved API keys roam with the user's
  credentials (see the table above).
- Dictated text is pasted into other applications, which keep their own
  copies (documents, chat history, cloud sync).
- With external processing enabled, transcripts are sent to the chosen
  provider and are subject to that provider's retention.
- Deleted files may remain recoverable on disk until overwritten (encryption
  limits this to someone with the user's unlocked session or keys).

## Application-level encryption: assessment

Encrypting `history.db` and recordings with a key from the OS credential
store was considered. It would protect against offline copies of the profile
(for example a backup without the credential store) but **not** against code
running as the user, which can fetch the same key. With full-disk encryption
and short retention, the remaining benefit is small compared with the risk of
data loss on credential-store resets. It is not implemented; minimal retention
and offline-only operation are the recommended controls.

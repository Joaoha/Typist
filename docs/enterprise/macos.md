# Deploying Typist on macOS

Typist supports macOS 10.15 or later on Apple silicon (`aarch64-apple-darwin`)
and Intel (`x86_64-apple-darwin`); CI builds both. Apple Intelligence
post-processing is Apple silicon only and runs on the device.

Status: no Xenon-signed or notarised build exists yet, and none of this has
been tested on a managed Mac.

## Signing and notarisation (blocking)

Managed deployment needs a build signed with **your** Developer ID Application
certificate and notarised by Apple; see
[signing-and-provenance.md](signing-and-provenance.md). Without it Gatekeeper
blocks the app and privacy (TCC) approvals cannot be tied to a stable code
requirement.

## Packaging for Intune

- Use the notarised `.dmg` with Intune's macOS app (DMG) type, or wrap
  `Typist.app` in a signed flat package (`productbuild --sign "Developer ID Installer: ..."`)
  for the macOS LOB / PKG type.
- Detection: bundle id `com.joao.typist`, version = `CFBundleShortVersionString`
  (stamped from the build version; increase it every release).
- Typist is a menu-bar app (`LSUIElement`), so it shows no Dock icon until the
  settings window is opened.

## Managed preferences

Deploy `deploy/macos/com.joao.typist.plist` as an Intune "Preference file"
profile for domain `com.joao.typist`, or the full
`com.joao.typist.offline-only.mobileconfig` as a custom profile. See
[managed-policy.md](managed-policy.md) for keys and precedence.

## Privacy permissions (TCC)

| Permission                                                        | Why                                                        | Can MDM pre-approve?                                                                                                                                                                                                                                                                                                                                                                    |
| ----------------------------------------------------------------- | ---------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Microphone                                                        | Recording                                                  | **No.** Apple does not allow MDM to grant microphone access (PPPC can only deny it). Each user approves the prompt once; the prompt text comes from `NSMicrophoneUsageDescription`.                                                                                                                                                                                                     |
| Accessibility                                                     | Global shortcut detection and pasting text into other apps | **Yes**, with a PPPC payload (`com.apple.TCC.configuration-profile-policy`, service `Accessibility`, `Allowed = true`) whose `CodeRequirement` matches the signed app: `identifier "com.joao.typist" and anchor apple generic and certificate leaf[subject.OU] = "<YOUR TEAM ID>"`. This requires the Developer ID signing above; do not create the payload until the team id is known. |
| Input Monitoring (only if the fn/globe shortcut backend needs it) | Low-level key events                                       | Users can approve; MDM can pre-allow via PPPC `ListenEvent` for signed apps.                                                                                                                                                                                                                                                                                                            |

The PPPC profile is intentionally not included in this repository because its
code requirement depends on the signing team id that does not exist yet.

## Data locations and removal

- Settings, history, recordings, models: `~/Library/Application Support/com.joao.typist`
- Logs: `~/Library/Logs/com.joao.typist`
- API keys: login Keychain, service `com.joao.typist`
- Staged models (admin): `/Library/Application Support/Typist/models`

Removing the app does not remove user data. Deliberate removal for a user:

```sh
rm -rf "$HOME/Library/Application Support/com.joao.typist" "$HOME/Library/Logs/com.joao.typist"
security delete-generic-password -s com.joao.typist   # repeat until "could not be found"
```

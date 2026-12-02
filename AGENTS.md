# AGENTS.md

This file provides guidance to AI coding assistants working with code in this repository.

## Development Commands

**Prerequisites:**

- [Rust](https://rustup.rs/) (latest stable)
- [Bun](https://bun.sh/) package manager

**Core Development:**

```bash
# Install dependencies
bun install

# Run in development mode
bun run tauri dev
# If cmake error on macOS:
CMAKE_POLICY_VERSION_MINIMUM=3.5 bun run tauri dev

# Build for production
bun run tauri build

# Frontend only development
bun run dev        # Start Vite dev server
bun run build      # Build frontend (TypeScript + Vite)
bun run preview    # Preview built frontend
```

**Linting and Formatting (run before committing):**

```bash
bun run lint              # ESLint for frontend
bun run lint:fix          # ESLint with auto-fix
bun run format            # Prettier + cargo fmt
bun run format:check      # Check formatting without changes
bun run format:frontend   # Prettier only
bun run format:backend    # cargo fmt only
```

**Model Setup (Required for Development):**

```bash
mkdir -p src-tauri/resources/models
curl -o src-tauri/resources/models/silero_vad_v4.onnx https://blob.handy.computer/silero_vad_v4.onnx
```

For detailed platform-specific build setup, see [BUILD.md](BUILD.md).

## Architecture Overview

Typist is a cross-platform desktop speech-to-text application built with Tauri 2.x (Rust backend + React/TypeScript frontend).

### Backend Structure (src-tauri/src/)

- `lib.rs` - Main entry point, Tauri setup, manager initialization
- `managers/` - Core business logic:
  - `audio.rs` - Audio recording and device management
  - `model.rs` - Model downloading and management
  - `transcription.rs` - Speech-to-text processing pipeline
  - `history.rs` - Transcription history storage
  - `meeting/` - Meeting mode: `chunker.rs` (cuts audio into few-second chunks at pauses), `sources.rs` (mic and system audio are transcribed apart: speaker labels, clock alignment, backlog merging, echo guard), `screenshot.rs` (capture), `snip.rs` (the region overlay: freeze a monitor, crop the dragged area), `editor.rs` (title and annotations; the original image is kept and a flattened copy is rendered beside it), `assets.rs` (asset store and Markdown), `speakers.rs` (who spoke: a speaker row per voice that segments point at, the matched calendar event and its attendees; `agent_system/calendar_match.rs` fills them in when a meeting starts), `voices.rs` and `voices/` ("Tell voices apart on calls": fbank features and the CAM++ speaker embedding model on the system audio, online clustering into `voice:<n>` speakers, and voiceprints of speakers the user named, kept on the device), `captions.rs` + `teams_captions.rs` (Windows: read the Teams live captions pane over UI Automation during a Teams call and name "others" segments by caption speaker; the pure matching and diffing live in `captions.rs`; caption text is never stored)
- `audio_toolkit/` - Low-level audio processing:
  - `audio/` - Device enumeration, recording, resampling
  - `vad/` - Voice Activity Detection (Silero VAD)
- `commands/` - Tauri command handlers for frontend communication
- `cli.rs` - CLI argument definitions (clap derive)
- `shortcut.rs` - Global keyboard shortcut handling
- `settings.rs` - Application settings management
- `overlay.rs` - Recording overlay window (platform-specific)
- `signal_handle.rs` - `send_transcription_input()` reusable function
- `utils.rs` - Platform detection helpers

### Frontend Structure (src/)

- `App.tsx` - Main component with onboarding flow
- `components/` - React UI components:
  - `settings/` - Settings UI
  - `model-selector/` - Model management interface
  - `onboarding/` - First-run experience
  - `overlay/` - Recording overlay UI
  - `update-checker/` - App update notifications
  - `shared/`, `ui/`, `icons/`, `footer/` - Shared components
- `hooks/useSettings.ts` - Settings state management hook
- `stores/settingsStore.ts` - Zustand store for settings
- `bindings.ts` - Auto-generated Tauri type bindings (via tauri-specta)
- `overlay/` - Recording overlay window entry point
- `snip/` - Screenshot region overlay window (`snip_overlay`)
- `screenshot-editor/` - Screenshot title and annotation window (`screenshot_editor`); shapes live in `utils/annotations.ts`
- `lib/types.ts` - Shared TypeScript type definitions

### Key Architecture Patterns

**Manager Pattern:** Core functionality organized into managers (Audio, Model, Transcription) initialized at startup and managed via Tauri state.

**Command-Event Architecture:** Frontend → Backend via Tauri commands; Backend → Frontend via events.

**Pipeline Processing:** Audio → VAD → Whisper/Parakeet → Text output → Clipboard/Paste

**State Flow:** Zustand → Tauri Command → Rust State → Persistence (tauri-plugin-store)

### Technology Stack

**Core Libraries:**

- `whisper-rs` - Local Whisper inference with GPU acceleration
- `cpal` - Cross-platform audio I/O
- `vad-rs` - Voice Activity Detection
- `rdev` - Global keyboard shortcuts
- `rubato` - Audio resampling
- `rodio` - Audio playback for feedback sounds

### Application Flow

1. **Initialization:** App starts minimized to tray, loads settings, initializes managers
2. **Model Setup:** First-run downloads preferred Whisper model (Small/Medium/Turbo/Large)
3. **Recording:** Global shortcut triggers audio recording with VAD filtering
4. **Processing:** Audio sent to Whisper model for transcription
5. **Output:** Text pasted to active application via system clipboard

### Settings System

Settings are stored using Tauri's store plugin with reactive updates:

- Keyboard shortcuts (configurable, supports push-to-talk)
- Audio devices (microphone/output selection)
- Model preferences (Small/Medium/Turbo/Large Whisper variants)
- Audio feedback and translation options

### Single Instance Architecture

The app enforces single instance behavior — launching when already running brings the settings window to front rather than creating a new process. Remote control flags (`--toggle-transcription`, etc.) work by launching a second instance that sends args to the running instance via `tauri_plugin_single_instance`, then exits.

## Internationalization (i18n)

All user-facing strings must use i18next translations. ESLint enforces this (no hardcoded strings in JSX).

**Adding new text:**

1. Add key to `src/i18n/locales/en/translation.json`
2. Use in component: `const { t } = useTranslation(); t('key.path')`

**File structure:**

```
src/i18n/
├── index.ts           # i18n setup
├── languages.ts       # Language metadata
└── locales/
    ├── en/translation.json  # English (source)
    ├── de/, es/, fr/, ja/, ru/, zh/, ...
    └── ...
```

For translation contribution guidelines, see [CONTRIBUTING_TRANSLATIONS.md](CONTRIBUTING_TRANSLATIONS.md).

## Design System

**Page frame.** Every main section renders `Page` from `src/components/shell/Page.tsx` as its root (`title`, optional `sub`, optional `actions`, `children`). It owns the scroll area, the centred column (`max-w-[1440px] px-10 2xl:px-14`; prose inside keeps its own `max-w-[60ch]`–`[70ch]` measure) and the 104px header, so titles and content start in the same place on every page. Never add another `max-w-*` wrapper or page heading inside a page. Settings tabs render inside the Settings page and add no frame of their own. `tests/shell.spec.ts` checks this.

**Tokens.** Colours come from `src/styles/tokens.css`, keyed on `data-theme` on `:root` (four colourways, each with a light and a dark palette). Use the Tailwind names, not hex values:

| Class stem   | Use                                                              |
| ------------ | ---------------------------------------------------------------- |
| `paper`      | Window chrome: sidebar, footer                                   |
| `surface`    | The page and anything content sits on                            |
| `ink`        | Text                                                             |
| `muted`      | Secondary text                                                   |
| `accent`     | Fill of the one primary action, and "on" controls (white text)   |
| `accent-ink` | The accent as text, icon or outline (readable in light and dark) |
| `line`       | Hairline borders and dividers (`border-line`)                    |
| `wash`       | Hover and quiet fills (`bg-wash`)                                |

The older names (`text`, `background`, `mid-gray`, `logo-primary`, `background-ui`) are mapped onto these in `src/App.css` and still work.

**Type.** `ty-display` (Bricolage Grotesque: titles and figures), the default sans (Hanken Grotesk: everything you read), `ty-mono` or `font-mono` (JetBrains Mono: timestamps and shortcuts), `ty-eyebrow` (small uppercase label above a block). Fonts are bundled in `src/assets/fonts/`; the CSP does not allow remote fonts.

**Rows, not cards.** Lists are hairline rows: `SettingsGroup` + `SettingContainer` for settings, `ty-rows` for a custom list whose rows carry `px-4`, `ty-row-hover -mx-3 px-3` for clickable rows. No nested cards, no pills or badges for decoration, no coloured notice boxes (`Alert` is a neutral box with a coloured icon), hairline borders only. The accent is for the single primary action on a page (`<Button variant="primary">`) and for meaningful state; everything else is `secondary` or `ghost`.

**Title bar.** The main window draws its own title bar, `src/components/shell/TitleBar.tsx`, mounted in `src/main.tsx` above the app. On Windows the window has no native decorations and the bar is the drag region and carries minimise, maximise/restore and close; on macOS the native bar is an overlay and the bar is the strip behind the traffic lights; on Linux the native decorations stay and the bar renders nothing. Anything that fills the main window uses `h-full`, not `h-screen`, so it fits under the bar.

**Icons.** Every app, edition and tray icon is generated from `src-tauri/icons/source/typist-mark.svg` by `bun run icons` (`scripts/generate-icons.mjs`). Change the drawing or the script and regenerate; do not edit the PNG, ICO or ICNS files by hand.

**Theme.** The `accent_theme` setting (`garnet` default, `lagoon`, `periwinkle`, `mulberry`) is applied by `src/lib/theme.ts` in every window, and before first paint by `public/theme-init.js`.

## Code Style

**Rust:**

- Run `cargo fmt` and `cargo clippy` before committing
- Handle errors explicitly (avoid unwrap in production)
- Use descriptive names, add doc comments for public APIs

**TypeScript/React:**

- Strict TypeScript, avoid `any` types
- Functional components with hooks
- Tailwind CSS for styling
- Path aliases: `@/` → `./src/`

## CLI Parameters

Typist supports command-line parameters on all platforms for integration with scripts, window managers, and autostart configurations.

**Implementation:** `cli.rs` (definitions), `main.rs` (parsing), `lib.rs` (applying), `signal_handle.rs` (shared logic)

| Flag                     | Description                                                |
| ------------------------ | ---------------------------------------------------------- |
| `--toggle-transcription` | Toggle recording on/off on a running instance              |
| `--toggle-post-process`  | Toggle recording with post-processing on/off               |
| `--toggle-meeting`       | Start/stop meeting recording on a running instance         |
| `--cancel`               | Cancel the current operation on a running instance         |
| `--start-hidden`         | Launch without showing the main window (tray icon visible) |
| `--no-tray`              | Launch without system tray (closing window quits the app)  |
| `--debug`                | Enable debug mode with verbose (Trace) logging             |

**Key design decisions:**

- CLI flags are runtime-only overrides — they do NOT modify persisted settings
- Remote control flags work via `tauri_plugin_single_instance`: second instance sends args, then exits
- `send_transcription_input()` in `signal_handle.rs` is shared between signal handlers and CLI

## Debug Mode

Access debug features: `Cmd+Shift+D` (macOS) or `Ctrl+Shift+D` (Windows/Linux)

## Platform Notes

- **macOS**: Metal acceleration, accessibility permissions required for keyboard shortcuts
- **Windows**: Vulkan acceleration, code signing
- **Linux**: OpenBLAS + Vulkan, limited Wayland support, overlay uses GTK layer shell (disable with `HANDY_NO_GTK_LAYER_SHELL=1`)

## Troubleshooting

See the [Troubleshooting](README.md#troubleshooting) section in README.md.

## Project notes

Typist is a personal fork of [Handy](https://github.com/cjpais/Handy). Unlike upstream
Handy (which is under a feature freeze and has a heavyweight contribution process), this
fork is actively developed and **new features are welcome** — that is the point of the fork.

- The `.github/` PR and issue templates are inherited from upstream and describe Handy's
  governance, not this fork's. Treat them as optional reference, not mandatory process.
- Functional references to upstream infrastructure are intentionally preserved: model
  downloads from `blob.handy.computer`, the `handy-keys` crate, and the patched
  `cjpais/tauri` runtime. Do not rebrand these — they point at real, working resources.

**Commits:** Use conventional commit prefixes (`feat:`, `fix:`, `docs:`, `refactor:`, `chore:`). Focus the message on _why_, not _what_.

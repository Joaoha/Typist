# Build Instructions

This guide covers how to set up the development environment and build Typist from source across different platforms.

## Prerequisites

### All Platforms

- [Rust](https://rustup.rs/) (latest stable)
- [Bun](https://bun.sh/) package manager
- [Tauri Prerequisites](https://tauri.app/start/prerequisites/)

### Platform-Specific Requirements

#### macOS

- Xcode Command Line Tools
- Install with: `xcode-select --install`

##### Intel Mac (x86_64)

Prebuilt ONNX Runtime binaries are not available for Intel Macs. Install ONNX Runtime via Homebrew and link dynamically:

```bash
brew install onnxruntime
ORT_LIB_LOCATION=$(brew --prefix onnxruntime)/lib ORT_PREFER_DYNAMIC_LINK=1 bun run tauri dev
```

The same environment variables apply for production builds:

```bash
ORT_LIB_LOCATION=$(brew --prefix onnxruntime)/lib ORT_PREFER_DYNAMIC_LINK=1 bun run tauri build
```

#### Windows

- Microsoft C++ Build Tools
- Visual Studio 2019/2022 with C++ development tools
- Or Visual Studio Build Tools 2019/2022

The full list is longer (LLVM for whisper-rs bindings, the Vulkan SDK, CMake, long
paths, a short `CARGO_TARGET_DIR`). [`scripts/build-windows.ps1`](scripts/build-windows.ps1)
installs all of it with winget and builds the installers on an x64 PC:

```powershell
powershell -ExecutionPolicy Bypass -File build-windows.ps1
```

#### Linux

- Build essentials
- ALSA development libraries
- Install with:

  ```bash
  # Ubuntu/Debian
  sudo apt update
  sudo apt install build-essential libasound2-dev pkg-config libssl-dev libvulkan-dev vulkan-tools glslc libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgtk-layer-shell0 libgtk-layer-shell-dev patchelf cmake
  # Screen and window capture (xcap, for meeting screenshots)
  sudo apt install libpipewire-0.3-dev libspa-0.2-dev libgbm-dev libegl-dev libwayland-dev libxcb1-dev libxcb-randr0-dev libclang-dev

  # Fedora/RHEL
  sudo dnf groupinstall "Development Tools"
  sudo dnf install alsa-lib-devel pkgconf openssl-devel vulkan-devel \
    gtk3-devel webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel \
    gtk-layer-shell gtk-layer-shell-devel \
    cmake
  # Screen and window capture (xcap, for meeting screenshots)
  sudo dnf install pipewire-devel mesa-libgbm-devel mesa-libEGL-devel \
    wayland-devel libxcb-devel clang-devel

  # Arch Linux
  sudo pacman -S base-devel alsa-lib pkgconf openssl vulkan-devel \
    gtk3 webkit2gtk-4.1 libappindicator-gtk3 librsvg gtk-layer-shell \
    cmake
  # Screen and window capture (xcap, for meeting screenshots)
  sudo pacman -S pipewire mesa wayland libxcb clang
  ```

## Setup Instructions

### 1. Clone the Repository

```bash
git clone git@github.com:joaoha/Typist.git
cd Typist
```

### 2. Install Dependencies

```bash
bun install
```

### 3. Start Dev Server

```bash
bun tauri dev
```

### 4. Build for Production

```bash
bun run tauri build
```

This compiles a release binary and generates platform-specific bundles (deb, rpm, AppImage on Linux; dmg on macOS; msi on Windows).

### Brand builds (Agent System)

Two branded builds connect to an Agent System deployment out of the box:

```bash
bun run tauri:build:agent-purple   # Agent Purple Typist (agent.bashai.io)
bun run tauri:build:agentx         # AgentX Typist (agentx.xenonapps.net)
```

Each script sets `TYPIST_BRAND` (compiled in with `option_env!`, selecting the default server and its display name) and merges `src-tauri/tauri.<brand>.conf.json` (product name, identifier, icons under `src-tauri/icons/<brand>/`). Set `TYPIST_API_BASE` to point a build at another deployment. The unbranded `bun run tauri build` has no default server; the user enters it under Advanced settings.

## Linux Install (from source)

The raw binary (`src-tauri/target/release/typist`) cannot run standalone — it needs Tauri resource files (tray icons, sounds, VAD model) to be co-located at the expected path.

**Install from the deb bundle** (works on any Linux distro):

```bash
cd /tmp
ar x /path/to/Typist/src-tauri/target/release/bundle/deb/Typist_*_amd64.deb data.tar.gz
tar xzf data.tar.gz
sudo cp usr/bin/typist /usr/bin/
sudo cp -r usr/lib/Typist /usr/lib/
sudo cp -r usr/share/icons/hicolor/* /usr/share/icons/hicolor/
sudo cp usr/share/applications/Typist.desktop /usr/share/applications/
```

After subsequent rebuilds, only the binary needs re-copying:

```bash
sudo cp src-tauri/target/release/typist /usr/bin/
```

Resources only need re-copying if they change upstream (new icons, sounds, etc.).

## Troubleshooting

### AppImage build fails on Arch / rolling-release distros

`linuxdeploy` bundles its own `strip` binary which is too old to process system libraries built with newer toolchains on rolling-release distros (Arch, CachyOS, Manjaro, EndeavourOS).

The error from Tauri:

```
Bundling Typist_*_amd64.AppImage
failed to bundle project `failed to run linuxdeploy`
```

Tauri swallows the real linuxdeploy error. To see it, run linuxdeploy manually:

```bash
cd src-tauri/target/release/bundle/appimage
~/.cache/tauri/linuxdeploy-x86_64.AppImage --appimage-extract-and-run \
  --appdir Typist.AppDir --plugin gtk --output appimage
```

**Workaround:** The binary, deb, and rpm bundles all build fine — only the AppImage step fails. To skip it:

```bash
bun run tauri build -- --bundles deb
```

Then install using the deb extraction method above.

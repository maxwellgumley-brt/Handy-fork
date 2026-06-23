# Build Instructions

This guide covers how to set up the development environment and build Handy from source across different platforms.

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
- **Vulkan SDK** (required for the GPU-accelerated Whisper backend). Download from the [LunarG Vulkan SDK page](https://vulkan.lunarg.com/sdk/home#windows) — built and tested with **1.4.350.0** ([direct installer](https://sdk.lunarg.com/sdk/download/1.4.350.0/windows/vulkansdk-windows-X64-1.4.350.0.exe)). After installing, confirm the `VULKAN_SDK` environment variable is set to the install directory (the installer sets it by default).

> **This fork (Windows):** whisper.cpp's Vulkan shader generator nests build paths past Windows' 260-char `MAX_PATH` limit. The [`scripts/build.ps1`](scripts/build.ps1) helper works around it by mapping a short `H:` drive to the build output and pointing Cargo there — use `scripts\build.ps1 dev` / `scripts\build.ps1 build` instead of calling `tauri` directly. See [`LOCAL_BUILD_NOTES.md`](LOCAL_BUILD_NOTES.md) for the full local setup (toolchain env vars, the streaming-model backup, and why the model isn't bundled).

#### Linux

- Build essentials
- ALSA development libraries
- Install with:

  ```bash
  # Ubuntu/Debian
  sudo apt update
  sudo apt install build-essential libasound2-dev pkg-config libssl-dev libvulkan-dev vulkan-tools glslc libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgtk-layer-shell0 libgtk-layer-shell-dev patchelf cmake

  # Fedora/RHEL  (Fedora 41+ uses dnf5: `dnf group install development-tools`)
  sudo dnf install @development-tools
  sudo dnf install alsa-lib-devel pkgconf openssl-devel \
    vulkan-devel vulkan-loader-devel glslc mesa-vulkan-drivers \
    gtk3-devel webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel \
    gtk-layer-shell gtk-layer-shell-devel \
    clang cmake patchelf

  # Arch Linux
  sudo pacman -S base-devel alsa-lib pkgconf openssl vulkan-devel \
    gtk3 webkit2gtk-4.1 libappindicator-gtk3 librsvg gtk-layer-shell \
    clang cmake shaderc
  ```

  > **Why the less-obvious deps:** `clang` provides `libclang`, which `whisper-rs`'s
  > build (bindgen) requires; `glslc`/`shaderc` is needed by whisper.cpp's Vulkan
  > shader generator; the Vulkan **driver** (`mesa-vulkan-drivers`, or your GPU
  > vendor's package) provides GPU acceleration at runtime. On Wayland (Fedora's
  > default) the recording overlay uses `gtk-layer-shell`; if it misbehaves, launch
  > with `HANDY_NO_GTK_LAYER_SHELL=1`.

#### Linux — ONNX Runtime

The streaming transcription model requires ONNX Runtime. The shared libraries are
bundled into the `.deb` package automatically (via `tauri.conf.json` deb `files`),
so end users do not need a separate install. However, the build itself needs the
ONNX Runtime headers and libraries available at compile time:

```bash
# Download and extract (needed at build time)
cd /tmp
curl -LO https://github.com/microsoft/onnxruntime/releases/download/v1.24.2/onnxruntime-linux-x64-1.24.2.tgz
tar xzf onnxruntime-linux-x64-1.24.2.tgz
```

Set these environment variables before building:

```bash
export ORT_LIB_LOCATION=/tmp/onnxruntime-linux-x64-1.24.2/lib
export ORT_PREFER_DYNAMIC_LINK=1
```

> **Optional CPU flags:** If you do not have AVX2-capable hardware, also set
> `GGML_NATIVE=OFF GGML_AVX=OFF GGML_AVX2=OFF GGML_FMA=OFF GGML_F16C=OFF`
> to avoid illegal-instruction crashes from whisper.cpp.

## Setup Instructions

### 1. Clone the Repository

```bash
git clone git@github.com:cjpais/Handy.git
cd Handy
```

> **This fork:** the streaming model is checked in under `model-backup/` via Git LFS
> (~2.4 GB) purely as a backup — it is **not** needed to build or run (the app
> downloads the model at runtime). To avoid pulling it, clone with
> `GIT_LFS_SKIP_SMUDGE=1 git clone <url>` (you'll get small LFS pointer files instead).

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

## Linux Install (from source)

The raw binary (`src-tauri/target/release/handy`) cannot run standalone — it needs Tauri resource files (tray icons, sounds, VAD model) to be co-located at the expected path.

**Install from the deb bundle** (works on any Linux distro):

```bash
cd /tmp
ar x /path/to/Handy/src-tauri/target/release/bundle/deb/Handy_*_amd64.deb data.tar.gz
tar xzf data.tar.gz
sudo cp usr/bin/handy /usr/bin/
sudo cp -r usr/lib/Handy /usr/lib/
sudo cp -r usr/share/icons/hicolor/* /usr/share/icons/hicolor/
sudo cp usr/share/applications/Handy.desktop /usr/share/applications/
```

After subsequent rebuilds, only the binary needs re-copying:

```bash
sudo cp src-tauri/target/release/handy /usr/bin/
```

Resources only need re-copying if they change upstream (new icons, sounds, etc.).

## Troubleshooting

### AppImage build fails on Arch / rolling-release distros

`linuxdeploy` bundles its own `strip` binary which is too old to process system libraries built with newer toolchains on rolling-release distros (Arch, CachyOS, Manjaro, EndeavourOS).

The error from Tauri:

```
Bundling Handy_*_amd64.AppImage
failed to bundle project `failed to run linuxdeploy`
```

Tauri swallows the real linuxdeploy error. To see it, run linuxdeploy manually:

```bash
cd src-tauri/target/release/bundle/appimage
~/.cache/tauri/linuxdeploy-x86_64.AppImage --appimage-extract-and-run \
  --appdir Handy.AppDir --plugin gtk --output appimage
```

**Workaround:** The binary, deb, and rpm bundles all build fine — only the AppImage step fails. To skip it:

```bash
bun run tauri build -- --bundles deb
```

Then install using the deb extraction method above.

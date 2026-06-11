# Local Build Notes (Windows) — this fork

Personal setup notes for building Handy on this machine. Not part of upstream.
Everything lives under `C:\Handy`.

## TL;DR — build & run

```powershell
subst H: C:\Handy\target      # once per login session (see "Why H:" below)
bun tauri dev                 # run the app (hot reload)
bun tauri build               # produce the installer (MSI/NSIS)
```

If `bun` isn't found, open a **new** terminal (the installer added it to PATH),
or call it directly: `& "$env:USERPROFILE\.bun\bin\bun.exe" tauri dev`.

## One-time setup (already done on this machine)

These are installed/persisted and survive reboots:

- **Bun** — JS package manager (`~\.bun`), added to user PATH.
- **JS deps** — `bun install` (run again if `package.json` changes).
- **libclang** — needed by `whisper-rs-sys` bindgen. Installed as the prebuilt
  Python wheel (no admin): `python -m pip install --user libclang`.
  Persisted env: `LIBCLANG_PATH` (User) → `...\Python313\site-packages\clang\native`.
- **Vulkan SDK 1.4.350.0** — needed by the `whisper-vulkan` GPU backend (build-time:
  `vulkan-1.lib`, `glslc.exe`, headers). Installed to `C:\VulkanSDK\1.4.350.0` (the one
  step that required admin). Sets `VULKAN_SDK` (Machine) automatically.
- **VAD model** — `src-tauri/resources/models/silero_vad_v4.onnx` is present.

Prereqs that were already on the machine: Rust (msvc), Node, CMake, VS Build Tools
2022 (C++), WebView2.

## Why the `H:` drive alias

whisper.cpp's Vulkan **shader generator** nests CMake + MSBuild paths ~255 chars deep.
Windows' MAX_PATH limit is 260, and our real path
`C:\Handy\src-tauri\target\...` blows past it. MSBuild's file tracker ignores the
long-path registry flag, so the fix is to keep the build root short.

`subst H: C:\Handy\target` makes the build root just `H:\` (3 chars). Cargo is told to
use it via `.cargo/config.toml` → `target-dir = "H:/"`. **The build output still lives
physically in `C:\Handy\target`** — `H:` is only an alias used during compilation.

- The alias is **session-only**: re-run `subst H: C:\Handy\target` after each reboot.
- Check it's mapped: `subst` (should list `H:\: => C:\Handy\target`).
- The `.cargo/config.toml` change is marked git **skip-worktree**, so it stays local and
  never shows in `git status` or gets committed. To see/undo it:
  `git update-index --no-skip-worktree .cargo/config.toml`.

## Don't need GPU? (simpler, no `H:` needed)

The whole path mess comes only from the Vulkan backend. To build CPU-only, edit
`src-tauri/Cargo.toml` under `[target.'cfg(windows)'.dependencies]`:

```toml
transcribe-rs = { version = "0.3.3", features = ["whisper-cpp", "ort-directml"] }
```

(i.e. `whisper-cpp` instead of `whisper-vulkan`). Then no `subst`/`H:` is required and
the build sits at the normal `src-tauri/target`. Whisper runs on CPU — correct, just
slower than GPU.

## Git / fork

`origin` points at upstream `cjpais/Handy`. Add your own fork as a remote when ready:

```powershell
git remote add fork https://github.com/<you>/Handy.git
```

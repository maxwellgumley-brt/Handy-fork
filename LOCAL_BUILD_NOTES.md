# Local Build Notes (Windows) — this fork

Personal setup notes. Not part of upstream.

- **Source repo:** `C:\Users\Max\code\handy-fork` (here).
- **Build artifacts:** `C:\Handy\target` (kept out of the source tree; see "Why H:").

## TL;DR — build & run

```powershell
scripts\build.ps1 dev      # hot-reload dev app
scripts\build.ps1 build    # produce the MSI/NSIS installers
```

`scripts\build.ps1` sets the toolchain env, maps `H:` → `C:\Handy\target`, and
runs `bun tauri`. To do it by hand: `subst H: C:\Handy\target` then `bun tauri dev`.
If `bun` isn't found, open a new terminal or use `& "$env:USERPROFILE\.bun\bin\bun.exe"`.

## Why the `H:` drive alias (MAX_PATH)

whisper.cpp's Vulkan **shader generator** nests CMake/MSBuild paths ~255 chars deep.
Windows' MAX_PATH is 260, and this repo's own path plus `src-tauri\target\...` blows
past it. MSBuild's file tracker ignores the long-path registry flag, so the fix is a
**short build root**: `subst H: C:\Handy\target` makes it `H:\` (3 chars). Cargo is
pointed there via `.cargo/config.toml` → `target-dir = "H:/"`. Only the *build output*
uses the alias; the **source stays here**.

- The alias is **session-only** — `scripts\build.ps1` re-creates it; or re-run
  `subst H: C:\Handy\target` after each reboot.
- `.cargo/config.toml` and `src-tauri/tauri.conf.json` are marked git **skip-worktree**
  (local-only): the first sets `target-dir`, the second disables code-signing + updater
  artifacts so the installer builds unsigned. List them with `git ls-files -v | sls '^S'`;
  undo with `git update-index --no-skip-worktree <file>`.

## One-time setup (already done on this machine)

Persisted, survive reboots: **Bun** (`~\.bun`, on PATH), JS deps (`bun install`),
**libclang** via `python -m pip install --user libclang` (`LIBCLANG_PATH`, User),
**Vulkan SDK 1.4.350.0** at `C:\VulkanSDK\1.4.350.0` (`VULKAN_SDK`, Machine — the one
admin step), and the VAD model at `src-tauri/resources/models/silero_vad_v4.onnx`.
Already present: Rust (msvc), Node, CMake, VS Build Tools 2022 (C++), WebView2.

## Leftover `C:\Handy` full copy

The whole repo was once relocated to `C:\Handy`; it's since been moved back here.
`C:\Handy` still holds a redundant copy of the old repo alongside `target\`. It's
harmless (builds only write to `C:\Handy\target`). To remove the clutter, **after a
reboot** (clears stale file locks):

```powershell
Remove-Item C:\Handy -Recurse -Force   # then scripts\build.ps1 recreates C:\Handy\target
```

## Streaming model (incremental STT)

The `feat/streaming-stt` branch adds a live-preview Parakeet model. Select
**"Parakeet Streaming (English)"** in Settings → Models (downloads ~2.35 GB from
HuggingFace) to see text appear as you speak. To go CPU-only for the *batch* models
(no Vulkan/`H:` needed), set the Windows `transcribe-rs` features to `whisper-cpp`
instead of `whisper-vulkan` in `src-tauri/Cargo.toml`.

## Git / remotes

- `origin` → upstream `cjpais/Handy` (for pulling updates).
- `fork` → `http://192.168.10.10:3000/max/Handy-Fork.git` (your Gitea).
- Credentials persist via Git Credential Manager (`credential.helper manager`).
- Push: `git push -u fork --all`.

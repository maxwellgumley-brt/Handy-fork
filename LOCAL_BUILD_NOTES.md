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

The `feat/streaming-stt` branch adds a live-preview Parakeet model. It is the
default selected model; on a fresh install the app **downloads it at runtime** on
first use (the stock model-download flow). To go CPU-only for the *batch* models
(no Vulkan/`H:` needed), set the Windows `transcribe-rs` features to `whisper-cpp`
instead of `whisper-vulkan` in `src-tauri/Cargo.toml`.

### Model backup (checked in, NOT bundled)

The streaming model is versioned in the repo at `model-backup/nemotron-streaming-en-0.6b/`
via **Git LFS** (see `.gitattributes`) purely as a backup — it is deliberately kept
**out of** `src-tauri/resources/` so Tauri does **not** bundle it into the installer.

**Why not bundle it.** We tried, and Windows installers can't carry it:

- `encoder.onnx.data` is 2.45 GB. Every installer packager (NSIS `makensis`, WiX
  `light.exe`) has a hard `2^31` (~2 GB) **per-file** limit, and a separate ~2 GB
  **total-installer** limit. 64-bit/NSISBI only lifts the total, not per-file.
- Splitting the file into `<2 GB` parts cleared the per-file limit, but the model
  parts total 2.4 GB, which then blew past the ~2 GB *total* installer cap. So a
  stock NSIS/WiX installer simply can't contain this model.

The committed copy is stored as `<2 GB` split parts (`encoder.onnx.data.partNN`) so
it pushes cleanly to any LFS server (no single file over the common 2 GB LFS cap).
To reconstruct the original weight file: `cat encoder.onnx.data.part* > encoder.onnx.data`.

A fresh clone must run `git lfs pull` to materialize the real files (otherwise only
LFS pointer files are present).

## Git / remotes

- `origin` → upstream `cjpais/Handy` (for pulling updates).
- `fork` → `http://m3.home.local:3000/max/Handy-Fork.git` (your Gitea).
  - **Use the `m3.home.local` hostname, not the `192.168.10.10` IP.** The IP host
    falls through to Git Credential Manager (which only had a stale refresh token →
    auth failures). The hostname is configured in `~/.gitconfig` with
    `credential.http://m3.home.local:3000.helper = store`, so it reuses the saved
    plaintext credential in `~/.git-credentials` (`max@m3.home.local:3000`) — the
    same one the other repos use. No reauthentication.
- Push: `git push -u fork --all`.
- **Pull with `scripts\pull.ps1`, not `git pull`.** `src-tauri/tauri.conf.json` and
  `.cargo/config.toml` are `skip-worktree` (local-only edits), so a plain `git pull`
  aborts with "local changes would be overwritten" whenever an incoming commit
  touches them — even though `git status` looks clean. `pull.ps1` un-skips, stashes,
  fast-forwards, reapplies, and re-skips automatically.

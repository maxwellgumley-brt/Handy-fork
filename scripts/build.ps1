<#
.SYNOPSIS
  Build or run Handy on Windows with the MAX_PATH workaround.

.DESCRIPTION
  whisper.cpp's Vulkan shader generator nests build paths past Windows'
  260-char limit, and this repo lives at a long path. Only the *build output*
  needs a short path — so this maps a 3-char drive (H:) to the artifact
  directory (C:\Handy\target) via `subst`, and points Cargo there. The source
  stays here in the repo.

.EXAMPLE
  scripts\build.ps1 dev      # hot-reload dev app
  scripts\build.ps1 build    # produce the MSI/NSIS installers
#>
param([string]$cmd = "dev")

# NOTE: do not set $ErrorActionPreference = "Stop" here — cargo/tauri write normal
# progress to stderr, which PowerShell 5.1 would turn into a terminating error and
# abort the build. We propagate bun's real exit code at the end instead.
$artifactDir = "C:\Handy\target"

# Run from the repo root so Tauri/Cargo configs resolve correctly.
Set-Location (Split-Path -Parent $PSScriptRoot)

# Toolchain env (persisted during initial setup).
$env:VULKAN_SDK = [Environment]::GetEnvironmentVariable("VULKAN_SDK", "Machine")
$env:LIBCLANG_PATH = [Environment]::GetEnvironmentVariable("LIBCLANG_PATH", "User")
$env:PATH = "$env:USERPROFILE\.bun\bin;$env:PATH"
$env:CARGO_TARGET_DIR = "H:\"

# Short build root: H: -> artifact dir (created if missing). Idempotent.
New-Item -ItemType Directory -Force -Path $artifactDir | Out-Null
if (-not (Test-Path "H:\")) {
  subst H: $artifactDir
  Write-Host "Mapped H: -> $artifactDir"
}

Write-Host "Running: bun tauri $cmd"
bun tauri $cmd
exit $LASTEXITCODE

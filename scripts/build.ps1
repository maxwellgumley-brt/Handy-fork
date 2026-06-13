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
$exitCode = $LASTEXITCODE   # capture immediately — the git calls below reset it

# After a successful installer build, stamp the NSIS setup .exe with the build
# date and short commit hash (e.g. Handy_0.8.3_x64-setup_2026-06-13_8fb77be.exe)
# so each build is identifiable, and delete previously-stamped exes so the folder
# doesn't accumulate stale installers. Only the setup .exe is stamped; the MSI is
# overwritten in place by Tauri each build.
if ($cmd -eq "build" -and $exitCode -eq 0) {
  $nsisDir = Join-Path $artifactDir "release\bundle\nsis"

  # Tauri writes the unstamped base name (Handy_<ver>_x64-setup.exe) each build.
  $base = Get-ChildItem -Path $nsisDir -Filter "Handy_*_x64-setup.exe" -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime | Select-Object -Last 1

  if ($base) {
    # Remove stamped exes from previous builds (base "-setup.exe" won't match).
    Get-ChildItem -Path $nsisDir -Filter "Handy_*_x64-setup_*.exe" -ErrorAction SilentlyContinue |
      ForEach-Object { Remove-Item $_.FullName -Force; Write-Host "Removed old build: $($_.Name)" }

    $date = Get-Date -Format "yyyy-MM-dd"
    $shortHash = (git rev-parse --short HEAD 2>$null)
    if (-not $shortHash) { $shortHash = "nogit" }

    $stamped = $base.Name -replace '\.exe$', "_${date}_${shortHash}.exe"
    Move-Item -Path $base.FullName -Destination (Join-Path $nsisDir $stamped) -Force
    Write-Host "Stamped installer: $stamped"
  } else {
    Write-Warning "No NSIS setup .exe found to stamp in $nsisDir"
  }
}

exit $exitCode

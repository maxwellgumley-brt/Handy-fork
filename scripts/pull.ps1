<#
.SYNOPSIS
  Pull while preserving local-only `skip-worktree` config files.

.DESCRIPTION
  This fork keeps a couple of files marked git `skip-worktree` so local-only
  build tweaks stay out of commits:
    - src-tauri/tauri.conf.json  (unsigned installer: createUpdaterArtifacts=false,
                                  no Windows signCommand)
    - .cargo/config.toml         (target-dir = H:/ for the MAX_PATH workaround)

  `git status` hides edits to those files, so a normal `git pull` aborts with
  "Your local changes to the following files would be overwritten by merge"
  whenever an incoming commit also touches them — even though the tree looks
  clean. This script handles that: un-skip the files, stash local edits,
  fast-forward, reapply the edits, then re-skip — so your local config survives.

  Only fast-forward pulls are performed. If your branch has diverged, it stops
  cleanly (after restoring your changes) so you can merge/rebase by hand.

.EXAMPLE
  scripts\pull.ps1
#>

# Run from the repo root so git paths resolve correctly.
Set-Location (Split-Path -Parent $PSScriptRoot)

# Discover skip-worktree files: `git ls-files -v` prefixes them with "S ".
$skipFiles = @(git ls-files -v | Where-Object { $_ -like 'S *' } | ForEach-Object { $_.Substring(2) })

if ($skipFiles.Count -gt 0) {
  Write-Host "Un-masking skip-worktree files: $($skipFiles -join ', ')"
  foreach ($f in $skipFiles) { git update-index --no-skip-worktree -- $f }
}

# Stash only if there is actually something to stash (porcelain now also shows
# the just-unmasked local edits).
$stashed = $false
if (git status --porcelain) {
  Write-Host "Stashing local changes..."
  git stash push -m "pull.ps1: local config" | Out-Null
  if ($LASTEXITCODE -eq 0) { $stashed = $true }
}

Write-Host "Pulling (fast-forward only)..."
git pull --ff-only
$pullOk = ($LASTEXITCODE -eq 0)

if ($stashed) {
  Write-Host "Reapplying local changes..."
  git stash pop
  if ($LASTEXITCODE -ne 0) {
    Write-Warning "Stash pop hit a conflict. Resolve it, then re-mask the files with:"
    foreach ($f in $skipFiles) { Write-Warning "  git update-index --skip-worktree -- $f" }
    exit 1
  }
}

# Re-mask the skip-worktree files so their local edits are hidden again.
if ($skipFiles.Count -gt 0) {
  foreach ($f in $skipFiles) { git update-index --skip-worktree -- $f }
  Write-Host "Re-masked skip-worktree files."
}

if (-not $pullOk) {
  Write-Warning "git pull did not fast-forward (branch may have diverged). Your local changes were restored; merge/rebase manually."
  exit 1
}

Write-Host "Done - up to date."

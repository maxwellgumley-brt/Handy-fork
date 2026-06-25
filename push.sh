#!/usr/bin/env bash
# Push the current branch to both remotes (origin + github).
set -e

branch=$(git rev-parse --abbrev-ref HEAD)

echo "Pushing $branch to origin..."
git push origin "$branch"

echo "Pushing $branch to github..."
git push github "$branch"

echo "Done."

#!/usr/bin/env bash
# Simulate two nightly commits and a stable promotion without touching real tags.
set -euo pipefail
plan=$(realpath "$(dirname "$0")/plan.sh")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
git init -q
git config user.name test
git config user.email test@example.com
mkdir -p packaging/desktop
touch packaging/desktop/builder.cjs
git add .
git commit -qm first
git tag nightly
export GITHUB_RUN_NUMBER=1 GITHUB_OUTPUT=$PWD/output GITHUB_REPOSITORY=sample/example
export GITHUB_SHA
GITHUB_SHA=$(git rev-parse HEAD)
export published=""
gh() { echo "$published"; }
export -f gh
CHANNEL=nightly bash "$plan"
published=$(sed -n 's/^tag=//p' output)
git tag "$published"
: > output
CHANNEL=nightly bash "$plan"
test ! -s output

# The stable build must use the published commit even if main has advanced.
git commit --allow-empty -qm change
GITHUB_SHA=$(git rev-parse HEAD)
CHANNEL=stable bash "$plan"
grep -Fx "sha=$(git rev-parse nightly)" output
grep -Fx 'tag=v0.1.0' output
git tag v0.1.0 nightly
if CHANNEL=stable bash "$plan" > rejected; then exit 1; fi
grep -q 'No newer nightly' rejected
git tag -f nightly
CHANNEL=nightly bash "$plan"
grep '^tag=nightly-v0\.1\.1-nightly\.' output

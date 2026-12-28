#!/usr/bin/env bash
set -euo pipefail

latest_tag() {
  git tag --list "$1" | grep -E "$2" | sort -V | tail -1 || true
}

stable=$(latest_tag 'v*' '^v[0-9]+\.[0-9]+\.[0-9]+$')
base=0.1.0
if [[ -n "$stable" ]]; then
  base="${stable%.*}.$((${stable##*.} + 1))"
  base=${base#v}
fi

sha=$GITHUB_SHA
version="$base-nightly.$(date -u +%Y%m%d).$GITHUB_RUN_NUMBER"
tag="nightly-v$version"
if [[ "$CHANNEL" != preview ]]; then
  last=$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases?per_page=100" \
    --jq '.[] | select(.prerelease and (.draft | not)) | .tag_name' |
    { grep -E '^nightly-v[0-9]+\.[0-9]+\.[0-9]+-nightly\.[0-9]{8}\.[0-9]+$' || true; } | sort -V | tail -1)
  if [[ "$CHANNEL" == stable ]]; then
    [[ -n "$last" ]] || { echo "::error::Publish a desktop nightly first."; exit 1; }
    sha=$(git rev-parse "refs/tags/$last^{commit}")
    version=${last#nightly-v}
    version=${version%%-*}
    tag="v$version"
    [[ "$version" == "$base" ]] || { echo "::error::No newer nightly to promote."; exit 1; }
  elif [[ "$CHANNEL" == nightly ]]; then
    sha=$(git rev-parse 'refs/tags/nightly^{commit}')
    if [[ -n "$last" && "$(git rev-parse "refs/tags/$last^{commit}")" == "$sha" ]]; then
      echo "Already published $sha."
      exit 0
    fi
  else
    exit 1
  fi
fi
git merge-base --is-ancestor "$sha" "$GITHUB_SHA"
git cat-file -e "$sha:packaging/desktop/builder.cjs"
printf 'sha=%s\nversion=%s\nchannel=%s\ntag=%s\n' "$sha" "$version" "$CHANNEL" "$tag" >> "$GITHUB_OUTPUT"

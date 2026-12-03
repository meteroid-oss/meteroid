#!/usr/bin/env bash
# Writes, next to each v1 spec, the breaks against v2.3.3 (which the v1 SDKs are built from) that
# `rest-api-compat` accepts: run it once a break is decided, and review the file's diff.
set -euo pipefail

image="${OASDIFF_IMAGE:-tufin/oasdiff:v1.33.0}"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp spec/api/v1/severity-levels.txt "$work/levels.txt"

for spec in spec/api/v1/openapi.json ee/spec/api/v1/openapi.json; do
  [ -f "$spec" ] || continue
  git show "v2.3.3:$spec" > "$work/base.json"
  cp "$spec" "$work/pr.json"
  out="$(dirname "$spec")/breaks-since-2.3.3.txt"
  {
    echo "# Breaks of $spec against v2.3.3, accepted: written by .github/scripts/accept-v1-breaks.sh."
    docker run --rm -v "$work:/specs:ro" "$image" breaking /specs/base.json /specs/pr.json \
      --severity-levels /specs/levels.txt --format json |
      jq -r '.[] | select(.level == 3) | "\(.operation) \(.path) \(.text)"' | sort -u
  } > "$work/accepted.txt"
  mv "$work/accepted.txt" "$out"
  echo "$out: $(($(wc -l < "$out") - 1)) accepted"
done

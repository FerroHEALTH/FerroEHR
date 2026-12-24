#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The smoke of a viewer IMAGE: it asks the image for its version, which must
# name a build date (#8096), then runs it, asks the sign-in page, and
# fetches every asset of the Vite bundle the page references from the same
# container. A viewer whose binary and bundle disagree, or whose image lacks
# its bundle, fails here (#2550). The browser journeys run against the
# binary and the bundle in ci.yml's test-viewer job.
#
# The image runs with the CDR account form on and a CDR that does not answer:
# the sign-in page renders without a CDR.
#
# Usage: docker/viewer/smoke.sh <image>
# Needs docker, curl, grep and openssl. No specification governs this: our
# own design.
set -euo pipefail

image="${1:?usage: docker/viewer/smoke.sh <image>}"
name="viewer-smoke-$$"
base="http://127.0.0.1:3000"

build="$(docker run --rm "$image" --version)"
echo "$build"
if ! grep -qE '^built: [0-9]{4}-[0-9]{2}-[0-9]{2}$' <<<"$build"; then
  echo "the viewer image names no build date: its build set no SOURCE_DATE_EPOCH (#8096)" >&2
  exit 1
fi

docker run -d --rm --name "$name" -p 127.0.0.1:3000:3000 \
  -e APP_KEY="base64:$(openssl rand -base64 32)" \
  -e APP_URL="$base" \
  -e FERROEHR_VIEWER__CDR__BASE_URL=http://127.0.0.1:9/ferroehr/rest/ \
  -e FERROEHR_VIEWER__SIGN_IN__BASIC=true \
  -e FERROEHR_VIEWER__SESSION__SECURE_COOKIE=false \
  "$image" >/dev/null
trap 'docker stop "$name" >/dev/null 2>&1 || true' EXIT

for i in $(seq 1 30); do
  curl -sf -o /dev/null "$base/up" && break
  [[ "$i" == 30 ]] && { echo "the viewer never answered /up" >&2; docker logs "$name" >&2; exit 1; }
  sleep 1
done

html="$(curl -sf "$base/sign-in")" || { echo "the viewer did not serve /sign-in" >&2; docker logs "$name" >&2; exit 1; }
assets="$(grep -oE '(href|src)="(https?://[^/"]+)?/build/[^"]+"' <<<"$html" | sed -E 's/^(href|src)="(https?:\/\/[^\/"]+)?//; s/"$//' | sort -u)"
if [[ -z "$assets" ]]; then
  echo "the sign-in page references no /build/ asset: the root view changed shape; update this smoke" >&2
  exit 1
fi
fail=0
while IFS= read -r asset; do
  code="$(curl -s -o /dev/null -w '%{http_code}' "$base$asset")"
  echo "$asset -> $code"
  [[ "$code" == 200 ]] || fail=1
done <<<"$assets"
if [[ "$fail" -ne 0 ]]; then
  echo "the viewer image references assets it does not ship (#2550)" >&2
  exit 1
fi
echo "viewer smoke: the image serves the sign-in page and its $(wc -l <<<"$assets" | tr -d ' ') bundle assets"

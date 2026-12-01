#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Render the version marker of a built book: every {{version:ferroehr}} in the
# HTML under <dir> becomes <version>, the release that book documents, so a
# link to a release asset names that release (#6439). A marker left over fails.
#
# Usage: scripts/site/version-markers.sh <dir> <version>   (version without the v)
set -euo pipefail
[[ "$#" -eq 2 ]] || {
  echo "usage: scripts/site/version-markers.sh <dir> <version>" >&2
  exit 2
}
dir="$1"
version="${2#v}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || {
  echo "version-markers: '$2' is not a release version" >&2
  exit 2
}
while IFS= read -r -d '' page; do
  VERSION="$version" perl -pi -e 's/\{\{version:ferroehr\}\}/$ENV{VERSION}/g' "$page"
done < <(find "$dir" -name '*.html' -print0)
if left=$(grep -rl --include='*.html' '{{version:ferroehr}}' "$dir"); then
  echo "version-markers: a version marker is left in: $left" >&2
  exit 1
fi

#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# console-screens.sh: refresh the book's viewer screenshots, and the
# README's picture with them, from the screens a CI run captured.
#
#   scripts/site/console-screens.sh RUN_ID
#
# The `test-viewer` job of ci.yml draws every page of the viewer over a stub
# CDR and uploads the captures as the `console-screens` artifact
# (desktop, desktop-dark and phone). This script downloads that artifact of
# the run RUN_ID with `gh run download`, empties
# website/book/src/viewer/img/ and copies in each capture a page of the book
# or the landing page names, <page>.png from desktop and <page>-dark.png from
# desktop-dark, so no screenshot of an earlier viewer stays beside the new
# ones and none lies there unused. A named picture with no capture stops the
# script before anything is removed. captured.txt records the run and
# its commit. No specification governs the screenshots: our own design.

set -euo pipefail

readonly RUN="${1:?usage: $0 RUN_ID}"
[[ "$RUN" =~ ^[0-9]+$ ]] || { echo "console-screens: a run id is a number: $RUN" >&2; exit 2; }
readonly REPO="FerroHEALTH/FerroEHR"
root="$(git rev-parse --show-toplevel)"
readonly IMG="$root/website/book/src/viewer/img"

work="$(mktemp -d)"
trap 'rm -r -- "$work"' EXIT
gh run download "$RUN" --repo "$REPO" --name console-screens --dir "$work"
for theme in desktop desktop-dark; do
  [[ -d "$work/screens/$theme" ]] || { echo "console-screens: run $RUN has no $theme captures" >&2; exit 1; }
done

# The pictures the book and the landing page name, by the capture's name.
named="$(grep -rhoE 'img/[a-z0-9-]+\.png' "$root/website/book/src/viewer" "$root/website/landing/index.html" "$root/README.md" |
  sed -E 's|^img/||; s|(-dark)?\.png$||' | sort -u)"
[[ -n "$named" ]] || { echo "console-screens: no page names a picture" >&2; exit 1; }
while IFS= read -r page; do
  for theme in desktop desktop-dark; do
    [[ -f "$work/screens/$theme/$page.png" ]] || { echo "console-screens: run $RUN has no $theme capture of $page" >&2; exit 1; }
  done
done <<< "$named"

mkdir -p "$IMG"
find "$IMG" -maxdepth 1 -type f \( -name '*.png' -o -name '*.txt' \) -delete
while IFS= read -r page; do
  cp "$work/screens/desktop/$page.png" "$IMG/$page.png"
  cp "$work/screens/desktop-dark/$page.png" "$IMG/$page-dark.png"
done <<< "$named"
sha="$(gh run view "$RUN" --repo "$REPO" --json headSha --jq .headSha)"
printf '# SPDX-FileCopyrightText: Cadasto B.V.\n# SPDX-License-Identifier: BUSL-1.1\nrun %s, commit %s\n' "$RUN" "$sha" > "$IMG/captured.txt"
echo "console-screens: $(find "$IMG" -maxdepth 1 -name '*.png' | wc -l | tr -d ' ') captures from run $RUN"

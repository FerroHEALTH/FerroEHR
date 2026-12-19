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
# website/book/src/viewer/img/ and copies each desktop capture in as
# <page>.png and each dark one as <page>-dark.png, so no screenshot of an
# earlier viewer stays beside the new ones. captured.txt records the run and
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

mkdir -p "$IMG"
find "$IMG" -maxdepth 1 -type f \( -name '*.png' -o -name '*.txt' \) -delete
for shot in "$work"/screens/desktop/*.png; do
  page="$(basename "$shot" .png)"
  cp "$shot" "$IMG/$page.png"
  dark="$work/screens/desktop-dark/$page.png"
  [[ -f "$dark" ]] || { echo "console-screens: $page has no dark capture" >&2; exit 1; }
  cp "$dark" "$IMG/$page-dark.png"
done
sha="$(gh run view "$RUN" --repo "$REPO" --json headSha --jq .headSha)"
printf '# SPDX-FileCopyrightText: Cadasto B.V.\n# SPDX-License-Identifier: BUSL-1.1\nrun %s, commit %s\n' "$RUN" "$sha" > "$IMG/captured.txt"
echo "console-screens: $(find "$IMG" -maxdepth 1 -name '*.png' | wc -l | tr -d ' ') captures from run $RUN"

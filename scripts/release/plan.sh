#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# The release facts the `plan` job of .github/workflows/release.yml verifies
# at the tagged commit, as ONE ordered list (no specification governs the list
# or its order: our own design). The plan job runs it in CI and
# scripts/release/preflight.sh runs it on a release branch before the tag is
# pushed, so the two cannot check different things.
#
#   plan.sh checks <tag> [--notes <file>]
#       Runs every check below at the working tree, in order, and writes the
#       release notes to <file> (default release-notes.md). A failing check is
#       named and the list goes on, so one run reports every finding; checks
#       that read the notes are skipped when the notes could not be composed.
#       Exit 1 when any check failed.
#   plan.sh prev-tag <tag>
#       Prints the release tag before <tag> by version order, read from
#       `git ls-remote` of origin: a pushed tag counts whether or not its
#       release published, and ancestry plays no part.
#   plan.sh definitions-tag <tag>
#       Prints the release whose shipped definitions the notes of <tag> are
#       compared with, nothing when no release before it recorded them. A
#       pre-release follows the nearest tag below it, candidates included; a
#       stable release follows the last stable one, or the nearest candidate
#       where that one has no record.
#   plan.sh published-tag <tag>
#       Prints the newest stable release tag below <tag> whose GitHub release
#       is published, skipping a pushed tag whose release never published,
#       read from `git ls-remote` of origin and the repository's releases.
#       The performance guard compares against its published images.
#   plan.sh notes <tag> <file>
#       Writes the release notes for <tag>: its changes, the support period
#       and the CRA user-information link. A stable release lists its
#       changelog section; a pre-release, which takes no section, lists the
#       fragments at the tagged commit as the stable cut will write them, and
#       its support period says it is not supported and names the stable
#       release that is.
#   plan.sh fragments <tag>
#       Runs the fragment check of the list alone: no fragment left at a
#       stable tag, no section of its own at a pre-release tag. CI runs it in
#       the merge queue on a change that moves the workspace to a stable
#       version, so a fragment merged ahead of the stable release PR fails
#       that PR before its tag can.
#   plan.sh release-date <tag>
#       Prints the release date of <tag>: the date on its changelog heading,
#       or the date of the commit checked out, in UTC, for a pre-release.
#   plan.sh support-end <YYYY-MM-DD>
#       Prints the month the support period of a release of that date ends.
#   plan.sh --self-test
#       Proves the ordering of prev-tag, published-tag and definitions-tag, the pre-release rule, the support
#       statement and support-end's arithmetic offline.
#
# The milestone check reads the tracker through gh (GH_TOKEN in CI, the
# logged-in gh locally); the chart check needs helm. Exit 2 on a usage error.
set -euo pipefail

readonly TAG_RE='^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$'

# GitHub refuses a release body over 125,000 characters. A changelog section
# over NOTES_SECTION_MAX bytes goes into the notes summarised, and the
# composed notes may not exceed NOTES_MAX bytes, which leaves room for the
# sections the release run appends. Bytes bound characters from above.
readonly NOTES_SECTION_MAX=90000
readonly NOTES_MAX=110000

usage() {
  echo "usage: plan.sh checks <tag> [--notes <file>] | prev-tag <tag> | definitions-tag <tag> | published-tag <tag> | notes <tag> <file> | fragments <tag> | release-date <tag> | support-end <YYYY-MM-DD> | --self-test" >&2
  exit 2
}

valid_tag() {
  local tag="$1"
  [[ "$tag" =~ $TAG_RE ]] || {
    echo "::error::plan: '$tag' is not a vX.Y.Z tag" >&2
    exit 2
  }
}

# ── The previous release ─────────────────────────────────────────────────────

# order_prev TAG: reads tag names on stdin and prints the release tag directly
# below TAG's release (its pre-release suffix dropped) by version order.
order_prev() {
  local base="${1%%-*}"
  { grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' || true; } | { grep -vxF "$base" || true; } |
    { cat; echo "$base"; } | sort -V | awk -v t="$base" '$0==t{print p; exit} {p=$0}'
}

prev_tag() {
  local tag="$1" prev
  prev="$(git ls-remote --tags --refs origin 'v*' | sed 's#.*refs/tags/##' | order_prev "$tag")"
  [[ -n "$prev" ]] || {
    echo "::error::plan: no release tag below ${tag%%-*}" >&2
    return 1
  }
  printf '%s\n' "$prev"
}

# order_before TAG: reads tag names on stdin and prints the release tag directly
# below TAG, pre-releases included. `sort -V` puts v6.0.0 before v6.0.0-rc1 and
# a `~` before the end of a name, so the suffix is written with one.
order_before() {
  local tag="$1"
  { grep -E "$TAG_RE" || true; } | { cat; echo "$tag"; } | sed 's/-/~/' | sort -V |
    sed 's/~/-/' | awk -v t="$tag" '$0==t{print p; exit} {p=$0}'
}

# definitions_tag TAG: the release the shipped definitions of TAG follow.
definitions_tag() {
  local tag="$1" tags stable="" prev
  tags="$(git ls-remote --tags --refs origin 'v*' | sed 's#.*refs/tags/##')" || return 1
  prerelease "${tag#v}" || stable="$(order_prev "$tag" <<<"$tags")"
  for prev in "$stable" "$(order_before "$tag" <<<"$tags")"; do
    [[ -n "$prev" ]] || continue
    # A tag that cannot be fetched is a failure, and never one without a record.
    fetch_tag "$prev" >&2 || return 1
    if git cat-file -e "$prev:deploy/definitions/published.sha256" 2>/dev/null; then
      printf '%s\n' "$prev"
      return 0
    fi
  done
}

# keep_published PUBLISHED: reads tag names on stdin and keeps those PUBLISHED
# names, one tag per line.
keep_published() {
  PUBLISHED="$1" awk 'BEGIN { n = split(ENVIRON["PUBLISHED"], list, "\n"); for (i = 1; i <= n; i++) if (list[i] != "") keep[list[i]] = 1 } ($0 in keep)'
}

# published_tag TAG: the newest stable release below TAG whose GitHub release
# is published; a draft or pre-release does not count, so neither does a tag
# whose release run stopped before finalize-release.
published_tag() {
  local tag="$1" released prev
  released="$(gh release list --repo "${GITHUB_REPOSITORY:-FerroHEALTH/FerroEHR}" --exclude-drafts \
    --exclude-pre-releases --limit 1000 --json tagName --jq '.[].tagName')" || {
    echo "::error::plan: the published releases could not be read" >&2
    return 1
  }
  prev="$(git ls-remote --tags --refs origin 'v*' | sed 's#.*refs/tags/##' | keep_published "$released" | order_prev "$tag")"
  [[ -n "$prev" ]] || {
    echo "::error::plan: no published release below ${tag%%-*}" >&2
    return 1
  }
  printf '%s\n' "$prev"
}

# fetch_tag TAG: makes refs/tags/TAG resolvable for a --since comparison. The
# CI checkout is shallow, so it fetches one commit; a full local clone fetches
# without --depth, which would otherwise make the clone shallow.
fetch_tag() {
  local tag="$1"
  if [[ "$(git rev-parse --is-shallow-repository)" == "true" ]]; then
    git fetch --no-tags --depth=1 origin "+refs/tags/$tag:refs/tags/$tag"
  elif ! git rev-parse -q --verify "refs/tags/$tag^{commit}" >/dev/null; then
    git fetch --no-tags origin "+refs/tags/$tag:refs/tags/$tag"
  fi
}

# ── The support period ───────────────────────────────────────────────────────

# support_end YYYY-MM-DD: the month and year five years after the date, as GNU
# `date -d "<date> +5 years" '+%B %Y'` gives it (a 29 February rolls into
# March), computed here so the preflight runs on BSD date too.
support_end() {
  local d="$1" y m day ey em
  local -a months=(January February March April May June July August September October November December)
  local -a mdays=(31 28 31 30 31 30 31 31 30 31 30 31)
  [[ "$d" =~ ^([0-9]{4})-([0-9]{2})-([0-9]{2})$ ]] || return 1
  y=$((10#${BASH_REMATCH[1]}))
  m=$((10#${BASH_REMATCH[2]}))
  day=$((10#${BASH_REMATCH[3]}))
  ((m >= 1 && m <= 12 && day >= 1)) || return 1
  leap() {
    local year="$1"
    ((year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)))
  }
  if ((m == 2)) && leap "$y"; then ((day <= 29)) || return 1; else ((day <= mdays[m - 1])) || return 1; fi
  ey=$((y + 5))
  em=$m
  if ((m == 2 && day == 29)) && ! leap "$ey"; then em=3; fi
  printf '%s %s\n' "${months[em - 1]}" "$ey"
}

# ── The release notes ────────────────────────────────────────────────────────

# stable_below VERSION: reads CHANGELOG.md on stdin and prints the newest
# release heading without a pre-release suffix whose version is below
# VERSION's release. A pre-release takes no heading, so the version order
# decides, never the heading's place.
stable_below() {
  local base="${1%%-*}" candidate
  while read -r candidate; do
    [[ "$candidate" != "$base" ]] || continue
    if [[ "$(printf '%s\n%s\n' "$candidate" "$base" | sort -V | sed -n 1p)" == "$candidate" ]]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done < <(sed -n 's/^## \[\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)\].*/\1/p')
}

# support_statement VERSION END STABLE: the body of the notes' support period.
# A pre-release is a test build of the version it precedes, so it promises no
# support of its own and names the stable release before it, which gets no patch release
# (SECURITY.md, Supported versions).
support_statement() {
  local version="$1" end="$2" stable="$3"
  if prerelease "$version"; then
    echo "This is a pre-release of ${version%%-*} for testing, and it is not a supported release: it receives no fixes, and the next pre-release or ${version%%-*} itself replaces it. Do not run it in production. ${stable} stays the newest stable release until ${version%%-*} is published, and it gets no patch release: fixes, security fixes included, ship only in the newest release (Regulation (EU) 2024/2847 Art 13(10)); see [SECURITY.md](https://github.com/FerroHEALTH/FerroEHR/blob/main/SECURITY.md#supported-versions)."
    return 0
  fi
  echo "Only the newest release is supported. When a new release is published, every earlier release stops receiving fixes: there are no maintenance branches, no long-term-support line and no backports. If you are not on the newest release, upgrade; upgrading is free. Under the Cyber Resilience Act, Cadasto B.V. commits to keep publishing security fixes for at least five years after each release (Art 13(8)) and ships them only in the newest release (Art 13(10)). For this release that commitment runs until the end of $end (Regulation (EU) 2024/2847 Art 13(19)); see [SECURITY.md](https://github.com/FerroHEALTH/FerroEHR/blob/main/SECURITY.md#supported-versions)."
}

# changelog_anchor HEADING: the anchor GitHub gives a Markdown heading:
# lower case, every character but a letter, a digit, a space, `-` and `_`
# dropped, and each space a `-`.
changelog_anchor() {
  local heading="$1"
  printf '%s' "$heading" | tr '[:upper:]' '[:lower:]' | tr -cd 'a-z0-9 _-' | tr ' ' '-'
}

# summarise_section SECTION FULL: SECTION rewritten in place, when it exceeds
# NOTES_SECTION_MAX bytes, to its opening paragraph, its Security subsection
# in full, and FULL, the line that links the whole list of changes. No
# specification governs this: our own design.
summarise_section() {
  local section="$1" full="$2" tmp
  [[ "$(wc -c <"$section" | tr -d ' ')" -gt "$NOTES_SECTION_MAX" ]] || return 0
  tmp="$(mktemp)"
  {
    awk 'BEGIN { started = 0 } /^### / { exit } /[^[:space:]]/ { started = 1 } started { print }' "$section" \
      | sed -e :a -e '/^[[:space:]]*$/{$d;N;ba' -e '}'
    echo
    echo "$full"
    awk '/^### Security$/ { on = 1; print ""; print; next } on && /^### / { exit } on { print }' "$section"
  } >"$tmp"
  mv "$tmp" "$section"
}

# full_list TAG VERSION: the line a summarised section links the whole list
# of changes with: the [VERSION] section of the tag's CHANGELOG.md, or, for a
# pre-release, the fragments under changelog.d/ at the tag.
full_list() {
  local tag="$1" version="$2" heading anchor
  if prerelease "$version"; then
    echo "The full list of changes is the fragments under [changelog.d/](https://github.com/FerroHEALTH/FerroEHR/tree/$tag/changelog.d) at $tag."
    return 0
  fi
  heading="$(sed -n "s/^## \(\[$version\].*\)/\1/p" CHANGELOG.md | sed -n 1p)"
  anchor="$(changelog_anchor "$heading")"
  echo "The full list of changes is the [$version] section of [CHANGELOG.md](https://github.com/FerroHEALTH/FerroEHR/blob/$tag/CHANGELOG.md#$anchor)."
}

# release_date VERSION: the date of a release: the date on its changelog
# heading, or, for a pre-release, which takes no section, the date of the
# tagged commit in UTC.
release_date() {
  local version="$1" date
  if prerelease "$version"; then
    TZ=UTC0 git log -1 --date=format-local:%Y-%m-%d --format=%cd HEAD
    return 0
  fi
  date="$(sed -n "s/^## \[$version\] - \([0-9-]*\).*/\1/p" CHANGELOG.md | sed -n 1p)"
  [[ -n "$date" ]] || return 1
  printf '%s\n' "$date"
}

# release_changes VERSION OUT: the changes a release's notes list, written to
# OUT. A stable release lists the [VERSION] section its cut assembled. A
# pre-release lists the [Unreleased] section as the stable cut would write it
# from the fragments at the tagged commit, so a fragment merged after the
# release PR is in the notes of the tag that follows it.
release_changes() {
  local version="$1" out="$2"
  if prerelease "$version"; then
    bash scripts/release/changelog.sh --preview | awk '
      /^## \[Unreleased\]/ { found = 1; next }
      found && (/^## \[/ || /^\[[^]]+\]: /) { exit }
      found { print }
    ' >"$out"
    if ! grep -q '[^[:space:]]' "$out"; then
      echo "::error::No fragment under changelog.d/ and no entry under [Unreleased]: $version would list no change." >&2
      return 1
    fi
    return 0
  fi
  if ! grep -q "^## \[$version\]" CHANGELOG.md; then
    echo "::error::CHANGELOG.md has no section for $version — releases are changelog-driven (Keep a Changelog). Add '## [$version] - YYYY-MM-DD' first." >&2
    return 1
  fi
  # Everything between "## [<version>]" and the next "## [" heading.
  awk -v ver="$version" '
    $0 ~ "^## \\[" ver "\\]" {found=1; next}
    found && /^## \[/ {exit}
    found {print}
  ' CHANGELOG.md >"$out"
  if ! grep -q '[^[:space:]]' "$out"; then
    echo "::error::The [$version] changelog section is empty." >&2
    return 1
  fi
}

# release_lead VERSION: the lead the notes of VERSION open with, from
# RELEASE_LEAD.md: what a user of the release wants to know first. Its heading
# names the release it was written for, and its first list is what the viewer's
# help page shows as new (app/ferroehr-viewer/build.rs). No specification
# governs this: our own design.
release_lead() {
  local version="$1" heading
  heading="$(sed -n 1p RELEASE_LEAD.md 2>/dev/null)"
  if [[ "$heading" != "# $version" ]]; then
    echo "::error::RELEASE_LEAD.md opens with '$heading' and not with '# $version'. Write the lead of this release in its release PR (docs/release.md)." >&2
    return 1
  fi
  if ! grep -q '^- ' RELEASE_LEAD.md; then
    echo "::error::RELEASE_LEAD.md lists nothing that is new in $version." >&2
    return 1
  fi
  tail -n +2 RELEASE_LEAD.md | sed '/./,$!d'
}

notes() {
  local tag="$1" out="$2" version="${1#v}" released end url lead
  lead="$(release_lead "$version")" || return 1
  release_changes "$version" "$out" || return 1
  summarise_section "$out" "$(full_list "$tag" "$version")"
  printf '%s\n\n%s\n' "$lead" "$(sed '/./,$!d' "$out")" >"$out.lead"
  mv "$out.lead" "$out"
  # CRA Art 13(19) and Annex II point 7: the end of the support commitment, at
  # least month and year, five years from the release date.
  if ! released="$(release_date "$version")" || ! end="$(support_end "$released")"; then
    echo "::error::The [$version] heading carries no release date to count the support period from." >&2
    return 1
  fi
  if prerelease "$version"; then
    stable="$(stable_below "$version" <CHANGELOG.md)"
    if [[ -z "$stable" ]]; then
      echo "::error::CHANGELOG.md has no stable release below [$version] to name as the supported one." >&2
      return 1
    fi
  fi
  {
    echo
    echo "### Support period"
    echo
    support_statement "$version" "$end" "${stable:-}"
  } >>"$out"
  # CRA Art 13(18): the Annex II information and instructions to the user, in
  # the book the docs-freeze leg cuts for this tag.
  url="$(bash scripts/checks/release-notes.sh --url "$tag")"
  {
    echo
    echo "### Information and instructions to the user (CRA Annex II)"
    echo
    echo "[CRA information and instructions to the user for $tag]($url): the manufacturer, the vulnerability contact, the support period, secure use, updates and decommissioning (Regulation (EU) 2024/2847 Art 13(18) and Annex II)."
  } >>"$out"
  # EHDS Art. 30(1)(d) and Art. 37: the revision of the EHR system's documents
  # in the FerroHEALTH book this release relies on, from its pin.
  {
    echo
    bash scripts/checks/release-notes.sh --ehds
  } >>"$out"
}

# ── The checks, one function each, run in the order of `list` ───────────────

# A release is cut only when its milestone is empty
# (.claude/rules/issue-workflow.md).
check_milestone() { bash scripts/release/milestone.sh check "$TAG"; }

check_version() {
  local manifest
  manifest="$(grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2)"
  if [[ "$manifest" != "$VERSION" ]]; then
    echo "::error::Tag $TAG does not match workspace version $manifest in Cargo.toml." >&2
    return 1
  fi
  echo "workspace version $manifest matches $TAG"
}

check_changelog_structure() { bash scripts/checks/changelog-structure.sh; }

# CRA Annex I Part II(2), (4) and (8): the changes the notes list say why a
# security fix ships with functional changes and name every advisory: the
# section the stable cut assembled, or for a pre-release the [Unreleased]
# section with the fragments folded in.
check_changelog_security() {
  bash scripts/checks/changelog-security.sh --self-test
  if prerelease "$VERSION"; then
    bash scripts/release/changelog.sh --check-preview
    return 0
  fi
  bash scripts/checks/changelog-security.sh --section "$VERSION"
}

# prerelease VERSION: true for a version with a "-" suffix (5.6.0-rc1), the
# rule .github/actions/release-kind applies to the tag.
prerelease() {
  local version="$1"
  [[ "$version" == *-* ]]
}

# The stable cut assembles every fragment under changelog.d/ into the section
# it writes and deletes them (scripts/release/changelog.sh --assemble), so a
# fragment left at the tagged commit is an entry the release notes would miss.
# A pre-release takes no section: its notes list the fragments at its tag and
# the fragments stay for the stable cut, so a section of its own is refused.
check_changelog_fragments() {
  local left
  bash scripts/release/changelog.sh --check
  if prerelease "$VERSION"; then
    if grep -q "^## \[$VERSION\]" CHANGELOG.md; then
      echo "::error::CHANGELOG.md has a [$VERSION] section, and a pre-release takes none: its notes are composed from the fragments at its tag. Remove the section." >&2
      return 1
    fi
    echo "a pre-release keeps the fragments under changelog.d/ for the stable cut, and its notes list them"
    return 0
  fi
  left="$(find changelog.d -maxdepth 1 -type f ! -name README.md | sort)"
  if [[ -n "$left" ]]; then
    echo "::error::changelog.d/ still holds fragments the cut did not assemble; run scripts/release/changelog.sh --assemble $VERSION <date> on the release branch:" >&2
    echo "$left" >&2
    return 1
  fi
  echo "no fragment is left under changelog.d/"
}

# EHDS Art. 30(2) and CRA Art. 13(3), 13(14): a release that changes the
# logging component or a declared security-relevant path carries its
# documentation; the previous release is taken by version.
check_change_control() {
  local prev
  prev="$(prev_tag "$TAG")"
  fetch_tag "$prev"
  bash scripts/checks/technical-documentation.sh --since "$prev"
  bash scripts/checks/cra-risk-assessment.sh --self-test
  bash scripts/checks/cra-risk-assessment.sh --since "$prev"
}

check_notes() {
  local prev changed
  notes "$TAG" "$NOTES"
  prev="$(definitions_tag "$TAG")"
  changed=""
  [[ -z "$prev" ]] || changed="$(bash scripts/release/changed-definitions.sh section "$prev" "$TAG")"
  [[ -z "$changed" ]] || printf '\n%s\n' "$changed" >>"$NOTES"
  echo "Release notes for $VERSION:"
  cat "$NOTES"
}

# The composed notes fit GitHub's release body limit with room for the
# sections the release run appends.
check_notes_size() {
  local size
  size="$(wc -c <"$NOTES" | tr -d ' ')"
  if [[ "$size" -gt "$NOTES_MAX" ]]; then
    echo "::error::The release notes for $TAG are $size bytes, over the $NOTES_MAX the release body leaves for them (GitHub refuses a body over 125,000 characters)." >&2
    return 1
  fi
  echo "release notes: $size bytes, under $NOTES_MAX"
}

check_notes_content() {
  bash scripts/checks/release-notes.sh --self-test
  if ! bash scripts/checks/release-notes.sh "$NOTES" "$TAG"; then
    echo "::error::The release notes for $TAG do not carry the CRA Annex II user information link or the support period (Regulation (EU) 2024/2847 Art 13(18) and (19))." >&2
    return 1
  fi
}

# A definition that changed under its id is named, for the products that ship a
# copy of it (#8658).
check_notes_definitions() {
  local prev
  prev="$(definitions_tag "$TAG")"
  if [[ -z "$prev" ]]; then
    echo "no release before $TAG recorded its definitions, so there is none to compare with"
    return 0
  fi
  bash scripts/release/changed-definitions.sh check "$NOTES" "$prev"
}

check_chart_appversion() { bash scripts/checks/chart-appversion.sh; }

# Every release publishes a different packaged chart, so every release needs a
# chart version nobody has published (#2818).
check_chart_unpublished() {
  local ref="ghcr.io/ferrohealth/charts/ferroehr" ver
  command -v helm >/dev/null || {
    echo "::error::helm is required to read the published chart versions" >&2
    return 1
  }
  ver="$(awk '$1 == "version:" {print $2; exit}' deploy/helm/ferroehr/Chart.yaml)"
  if helm show chart "oci://${ref}" --version "$ver" >/dev/null 2>&1; then
    echo "::error::chart version ${ver} is already published at ${ref} — every release ships a distinct packaged chart (injected release facts). Raise the chart version on main (deploy/helm/ferroehr/Chart.yaml, then deploy/helm/validate.sh --update) before you tag." >&2
    return 1
  fi
  echo "chart ${ver} is unpublished — the chart leg can ship it"
}

# The chart leg annotates the chart with this release's changes, image tags and
# pre-release mark. It runs after everything else is published, so a chart that
# cannot be annotated is found here, over a copy of the tree (#8094).
check_chart_annotations() { bash scripts/release/chart-annotations.sh check "$VERSION"; }

check_statement_version() { bash scripts/checks/statement-version.sh; }

check_citation() {
  local cff_ver
  cff_ver="$(sed -nE 's/^version:[[:space:]]*"?([^"]+)"?[[:space:]]*$/\1/p' CITATION.cff)"
  if [[ "$cff_ver" != "$VERSION" ]]; then
    echo "::error::CITATION.cff version ($cff_ver) != released version ($VERSION) — the release cut bumps CITATION.cff version and date-released together." >&2
    return 1
  fi
  echo "CITATION.cff version $cff_ver matches the released version."
}

# Zenodo ignores CITATION.cff whenever a .zenodo.json is present
# (https://help.zenodo.org/docs/github/describe-software/zenodo-json/).
check_zenodo() { bash scripts/render/zenodo-json.sh --check; }

# The tree pins :main, and the files the release attaches pin this release
# (scripts/release/quickstart-files.sh, #5003).
check_compose_tags() {
  bash scripts/checks/compose-image-tags.sh || return 1
  local dir rc=0
  dir="$(mktemp -d)"
  bash scripts/release/quickstart-files.sh stage "$dir" "$VERSION" || rc=1
  rm -rf "$dir"
  return "$rc"
}

# Each default demographic definition the release attaches stages with a
# checksum that verifies (scripts/release/definition-assets.sh, #5428).
check_definition_assets() {
  local dir rc=0
  dir="$(mktemp -d)"
  bash scripts/release/definition-assets.sh stage "$dir" || rc=1
  rm -rf "$dir"
  return "$rc"
}

check_docs_claims() { bash scripts/checks/docs-claims.sh --all; }

# EHDS Art. 28(b): the pinned information sheet and instructions for use name
# only keys this release reads, or the operator who follows them starts a
# server that refuses its configuration (#5534).
check_ehds_config_keys() {
  local dir rc=0 page
  dir="$(mktemp -d)"
  for page in information-sheet instructions-for-use; do
    bash scripts/release/system-documents.sh fetch "$page" "$dir/$page.md" || rc=1
  done
  [[ "$rc" -eq 0 ]] && { bash scripts/checks/ifu-config-keys.sh "$dir/information-sheet.md" "$dir/instructions-for-use.md" || rc=1; }
  rm -rf "$dir"
  return "$rc"
}

# The lockstep version the crates leg stamps answers the change since the
# newest openehr-* release by Cargo SemVer (#5353). The plan job hands the
# version it planned in CRATE_VERSION; preflight plans it here.
check_crate_semver() {
  local version="${CRATE_VERSION:-}"
  [[ -n "$version" ]] || version="$(bash scripts/release/publish-crates.sh plan)"
  bash scripts/checks/semver.sh check "$version"
}

# The list: "<function> <title>", in the order the plan job has always run
# them. A check that reads the notes comes after check_notes.
list() {
  cat <<'EOF'
check_milestone The milestone titled as the tag holds no open item
check_version The tag matches the workspace version
check_changelog_structure Changelog structure (no duplicate subsections, canonical types)
check_changelog_security The Security section of the release names its advisories and its reason
check_changelog_fragments The stable cut assembled every fragment, and a pre-release took no section
check_change_control The technical documentation and the CRA risk assessment follow their paths
check_notes The changes of this tag become the release notes
check_notes_size The release notes fit GitHub's release body limit
check_notes_content The release notes carry the CRA user information and the support period
check_notes_definitions The release notes name every definition whose text changed since the last release
check_chart_appversion The committed chart release facts are coherent
check_chart_unpublished The chart version is not already published
check_chart_annotations The chart takes this release's changes, image tags and pre-release mark
check_statement_version The ferroehr party statement's product version matches the workspace
check_citation CITATION.cff version matches the workspace version
check_zenodo .zenodo.json is in sync with CITATION.cff
check_compose_tags The compose files pin :main, and the attached quickstart this release
check_definition_assets The default demographic definitions stage as release assets with their checksums
check_docs_claims Documented keys resolve in their source
check_ehds_config_keys The pinned EHDS system documents name only configuration keys this release reads
check_crate_semver The openehr-* crate version answers the change by Cargo SemVer (cargo-semver-checks)
EOF
}

checks() {
  TAG="$1"
  VERSION="${TAG#v}"
  NOTES="$2"
  local fn title notes_ok=1 rc
  local -a failed=()
  while read -r fn title; do
    if [[ "$fn" == check_notes_* && "$notes_ok" -eq 0 ]]; then
      echo "skipped: $title (no notes were composed)"
      failed+=("$title (skipped: no notes)")
      continue
    fi
    if [[ "${GITHUB_ACTIONS:-}" == "true" ]]; then echo "::group::$title"; else echo "── $title"; fi
    set +e
    (
      set -e
      "$fn"
    )
    rc=$?
    set -e
    [[ "${GITHUB_ACTIONS:-}" == "true" ]] && echo "::endgroup::"
    if [[ "$rc" -ne 0 ]]; then
      echo "::error::plan: refused: $title" >&2
      failed+=("$title")
      [[ "$fn" == check_notes ]] && notes_ok=0
    fi
  done < <(list)
  if [[ "${#failed[@]}" -gt 0 ]]; then
    echo "plan: ${#failed[@]} check(s) refused $TAG:" >&2
    printf '  %s\n' "${failed[@]}" >&2
    return 1
  fi
  echo "plan: every release fact for $TAG verified at this tree"
}

self_test() {
  local fails=0 got refused="refused"
  expect() {
    local name="$1" have="$2" want="$3"
    if [[ "$have" != "$want" ]]; then
      echo "self-test: $name: got '$have', want '$want'" >&2
      fails=$((fails + 1))
    fi
  }
  got="$(printf '%s\n' v5.3.2 v5.10.0 v5.3.10 v4.9.9 v5.3.3-rc1 v5.4.0 | order_prev v5.4.0)"
  expect "version order, not lexical" "$got" "v5.3.10"
  got="$(printf '%s\n' v5.3.2 v5.3.3 v5.3.4 | order_prev v5.3.3)"
  expect "the tag itself is skipped" "$got" "v5.3.2"
  got="$(printf '%s\n' v5.3.2 v5.3.3 | order_prev v5.3.3-rc1)"
  expect "a pre-release compares as its release" "$got" "v5.3.2"
  got="$(printf '%s\n' v5.3.2 v5.3.3 | order_prev v5.4.0)"
  expect "an unpushed tag" "$got" "v5.3.3"
  got="$(printf '%s\n' v5.3.3 | order_prev v1.0.0)"
  expect "no tag below" "$got" ""
  got="$(printf '%s\n' v5.5.0 v5.6.0 v5.6.1 v5.6.2 | keep_published $'v5.5.0\nv5.6.0' | order_prev v5.6.3)"
  expect "a tag whose release never published is skipped" "$got" "v5.6.0"
  got="$(printf '%s\n' v5.6.0 v5.6.1 | keep_published $'v5.6.0\nv5.6.1\nv9.9.9' | order_prev v5.6.2)"
  expect "a published release is the baseline" "$got" "v5.6.1"
  got="$(printf '%s\n' v5.6.0 v5.6.1 | keep_published '' | order_prev v5.6.2)"
  expect "no published release below" "$got" ""
  expect "a release candidate is a pre-release" "$(prerelease 5.6.0-rc1 && echo yes || echo no)" "yes"
  expect "a dotted suffix is a pre-release" "$(prerelease 5.6.0-rc.1 && echo yes || echo no)" "yes"
  expect "a stable version is no pre-release" "$(prerelease 5.6.0 && echo yes || echo no)" "no"
  local log
  log="$(printf '%s\n' '## [Unreleased]' '' '## [5.6.0-rc2] - 2026-11-02' '' '## [5.6.0-rc1] - 2026-10-28' '' \
    '## [5.5.0] - 2026-10-27' '' '## [5.4.2] - 2026-10-25')"
  expect "the stable release below a release candidate" "$(stable_below 5.6.0-rc2 <<<"$log")" "5.5.0"
  expect "the stable release below a stable release" "$(stable_below 5.5.0 <<<"$log")" "5.4.2"
  expect "no stable release below" "$(stable_below 5.4.2 <<<"$log")" ""
  got="$(support_statement 5.6.0-rc1 "October 2031" 5.5.0)"
  [[ "$got" == *"not a supported release"* && "$got" == *"5.5.0 stays the newest stable release"* && "$got" != *"October 2031"* ]] ||
    expect "a pre-release promises no support of its own" "$got" "the pre-release statement naming 5.5.0"
  got="$(support_statement 5.5.0 "October 2031" "")"
  [[ "$got" == *"runs until the end of October 2031"* ]] ||
    expect "a release carries its support period" "$got" "the statement ending October 2031"
  expect "a plain date" "$(support_end 2026-10-23)" "October 2031"
  expect "a leap day into a common year" "$(support_end 2028-02-29)" "March 2033"
  expect "a leap day into a leap year" "$(support_end 2031-02-29 || echo "$refused")" "$refused"
  expect "the last day of a month" "$(support_end 2026-12-31)" "December 2031"
  expect "an empty date" "$(support_end "" || echo "$refused")" "$refused"
  expect "a month out of range" "$(support_end 2026-13-01 || echo "$refused")" "$refused"
  expect "a day out of range" "$(support_end 2026-04-31 || echo "$refused")" "$refused"
  definitions_self_test
  fragments_self_test
  notes_self_test
  bash scripts/perf/logging-record.sh --self-test >/dev/null || fails=$((fails + 1))
  bash scripts/release/expected-assets.sh --self-test >/dev/null || fails=$((fails + 1))
  if [[ "$fails" -gt 0 ]]; then
    echo "plan.sh self-test FAILED ($fails case(s))" >&2
    exit 1
  fi
  echo "plan.sh self-test OK"
}

# definitions_self_test: over a stub repository that is its own origin, whose
# releases from v6.0.0-rc2 on record their definitions, each tag follows the
# release it should.
definitions_self_test() {
  local stub
  stub="$(mktemp -d)"
  stub_git() {
    git -C "$stub" -c user.name=self-test -c user.email=self-test@example.org \
      -c commit.gpgsign=false -c tag.gpgsign=false -c core.hooksPath=/dev/null "$@"
  }
  stub_git init -q -b main
  stub_git remote add origin "$stub"
  stub_git commit -q --allow-empty -m "no record"
  stub_git tag v5.7.0
  stub_git tag v6.0.0-rc1
  mkdir -p "$stub/deploy/definitions"
  echo "aaa  P.patient.v3.0.0.adls" >"$stub/deploy/definitions/published.sha256"
  stub_git add deploy/definitions/published.sha256
  stub_git commit -q -m "a record"
  local tag
  for tag in v6.0.0-rc2 v6.0.0-rc9 v6.0.0-rc19; do stub_git tag "$tag"; done
  expect "the first candidate with a record follows none" "$(cd "$stub" && definitions_tag v6.0.0-rc2)" ""
  expect "a candidate follows the candidate before it" "$(cd "$stub" && definitions_tag v6.0.0-rc20)" "v6.0.0-rc19"
  expect "candidates order by number" "$(cd "$stub" && definitions_tag v6.0.0-rc10)" "v6.0.0-rc9"
  expect "a stable release after one with no record follows its candidate" "$(cd "$stub" && definitions_tag v6.0.0)" "v6.0.0-rc19"
  for tag in v6.0.0 v6.0.1-rc1 v6.0.1 v6.1.0-rc1; do stub_git tag "$tag"; done
  expect "a patch follows the stable release" "$(cd "$stub" && definitions_tag v6.0.1)" "v6.0.0"
  expect "the first candidate of a patch follows the stable release" "$(cd "$stub" && definitions_tag v6.0.1-rc1)" "v6.0.0"
  expect "a minor release follows the last stable one" "$(cd "$stub" && definitions_tag v6.1.0)" "v6.0.1"
  rm -rf "${stub:?}"
}

# notes_self_test: a section over NOTES_SECTION_MAX is summarised to its
# opening paragraph, its Security subsection and the link to the whole list,
# which for a pre-release is the fragments at its tag, and one under it is
# kept whole.
notes_self_test() {
  local stub section i
  stub="$(mktemp -d)"
  {
    echo "## [9.0.0] - 2026-11-28"
    echo
    echo "9.0.0 opens here."
    echo
    echo "### Added"
    echo
    for ((i = 0; i < 2000; i++)); do echo "- An added entry $i, long enough to count towards the summary threshold of the notes."; done
    echo
    echo "### Security"
    echo
    echo "- A security entry (GHSA-aaaa-bbbb-cccc)."
    echo
    echo "## [8.0.0] - 2026-01-01"
  } >"$stub/CHANGELOG.md"
  section="$stub/section.md"
  awk '/^## \[9/ { f = 1; next } f && /^## \[/ { exit } f { print }' "$stub/CHANGELOG.md" >"$section"
  cp "$section" "$stub/whole.md"
  (cd "$stub" && summarise_section "$section" "$(full_list v9.0.0 9.0.0)")
  expect "a long section is summarised under the threshold" \
    "$([[ "$(wc -c <"$section")" -lt "$NOTES_SECTION_MAX" ]] && echo yes)" "yes"
  expect "the summary keeps the opening paragraph" "$(grep -c '^9.0.0 opens here.$' "$section")" "1"
  expect "the summary keeps the Security subsection" "$(grep -c 'GHSA-aaaa-bbbb-cccc' "$section")" "1"
  expect "the summary drops the other entries" "$(grep -c 'An added entry' "$section")" "0"
  expect "the summary links the section" \
    "$(grep -c 'blob/v9.0.0/CHANGELOG.md#900---2026-11-28' "$section")" "1"
  cp "$stub/whole.md" "$section"
  (cd "$stub" && summarise_section "$section" "$(full_list v9.1.0-rc1 9.1.0-rc1)")
  expect "a pre-release's summary links the fragments at its tag" \
    "$(grep -c 'tree/v9.1.0-rc1/changelog.d' "$section")" "1"
  printf '\nShort.\n\n### Added\n\n- One.\n' >"$section"
  (cd "$stub" && summarise_section "$section" "$(full_list v9.0.0 9.0.0)")
  expect "a short section is kept whole" "$(grep -c '^- One.$' "$section")" "1"
  printf '# 9.1.0-rc1\n\nThe lead of this candidate.\n\n- **One** thing is new.\n' >"$stub/RELEASE_LEAD.md"
  expect "a lead is what stands under its heading" \
    "$(cd "$stub" && release_lead 9.1.0-rc1)" $'The lead of this candidate.\n\n- **One** thing is new.'
  expect "a lead of another release is refused" "$(cd "$stub" && release_lead 9.1.0-rc2 2>/dev/null || echo refused)" "refused"
  printf '# 9.1.0-rc1\n\nNothing.\n' >"$stub/RELEASE_LEAD.md"
  expect "a lead that lists nothing is refused" "$(cd "$stub" && release_lead 9.1.0-rc1 2>/dev/null || echo refused)" "refused"
  rm "$stub/RELEASE_LEAD.md"
  expect "a release without a lead is refused" "$(cd "$stub" && release_lead 9.1.0-rc1 2>/dev/null || echo refused)" "refused"
  rm -rf "${stub:?}"
}

# fragments_self_test: over a stub tree, a pre-release's changes are the
# fragments at the tagged commit, a fragment merged after its release PR
# included, its date is the commit's and its own section is refused; a stable
# tag with a fragment left is refused, and one whose cut assembled every
# fragment passes.
fragments_self_test() {
  local here stub rc
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  stub="$(mktemp -d)"
  mkdir -p "$stub/scripts/release" "$stub/changelog.d"
  cp "$here/plan.sh" "$here/changelog.sh" "$stub/scripts/release/"
  printf 'The fragment format.\n' > "$stub/changelog.d/README.md"
  printf '%s\n' '- A fix.' > "$stub/changelog.d/30-fix.fixed.md"
  printf '%s\n' '# Changelog' '' '## [Unreleased]' '' '## [0.0.3] - 2026-10-12' '' '### Added' '' '- The third release.' '' \
    '[unreleased]: https://example.org/r/compare/v0.0.3...HEAD' '[0.0.3]: https://example.org/r/releases/tag/v0.0.3' \
    > "$stub/CHANGELOG.md"
  stub_git() {
    git -C "$stub" -c user.name=self-test -c user.email=self-test@example.org \
      -c commit.gpgsign=false -c core.hooksPath=/dev/null "$@"
  }
  run_fragments() {
    local version="$1"
    rc=0
    bash "$stub/scripts/release/plan.sh" fragments "$version" > "$stub/out" 2>&1 || rc=$?
  }
  stub_git init -q -b main
  stub_git add -A
  GIT_COMMITTER_DATE='2026-10-13T23:30:00+02:00' stub_git commit -q -m "the release PR of 0.0.4-rc1"
  run_fragments v0.0.4-rc1
  expect "a pre-release with no section of its own" "$rc" "0"
  printf '%s\n' '- A feature merged after the release PR.' > "$stub/changelog.d/31-late.added.md"
  stub_git add -A
  GIT_COMMITTER_DATE='2026-10-13T23:45:00+02:00' stub_git commit -q -m "a feature"
  (cd "$stub" && release_changes 0.0.4-rc1 "$stub/changes") || expect "a pre-release's changes compose" "refused" "composed"
  expect "a pre-release lists a fragment merged after its release PR" \
    "$(grep -c '^- A feature merged after the release PR (#31)\.$' "$stub/changes")" "1"
  expect "a pre-release lists the fragment of its release PR" "$(grep -c '^- A fix (#30)\.$' "$stub/changes")" "1"
  expect "a pre-release lists no stable section" "$(grep -c 'The third release' "$stub/changes")" "0"
  expect "a pre-release is dated by its commit, in UTC" "$(cd "$stub" && release_date 0.0.4-rc1)" "2026-10-13"
  expect "the stable release below a pre-release with no heading" "$(stable_below 0.0.4-rc1 <"$stub/CHANGELOG.md")" "0.0.3"
  printf '%s\n' '# Changelog' '' '## [Unreleased]' '' '## [0.0.4-rc1] - 2026-10-13' '' '### Fixed' '' '- A fix (#30).' '' \
    '## [0.0.3] - 2026-10-12' > "$stub/CHANGELOG.md"
  run_fragments v0.0.4-rc1
  expect "a pre-release with a section of its own" "$rc" "1"
  stub_git checkout -q -- CHANGELOG.md
  run_fragments v0.0.4
  expect "a stable tag with fragments left" "$rc" "1"
  (cd "$stub" && bash scripts/release/changelog.sh --assemble 0.0.4 2026-10-15 >/dev/null)
  run_fragments v0.0.4
  expect "a stable tag whose cut assembled every fragment" "$rc" "0"
  (cd "$stub" && release_changes 0.0.4 "$stub/changes") || expect "a stable release's changes compose" "refused" "composed"
  expect "a stable release lists its section" "$(grep -c '^- A feature merged after the release PR (#31)\.$' "$stub/changes")" "1"
  expect "a stable release is dated by its heading" "$(cd "$stub" && release_date 0.0.4)" "2026-10-15"
  chmod -R u+w "$stub"
  rm -r -- "$stub"
}

main() {
  case "${1:-}" in
  checks)
    local tag="${2:-}" flag="${3:-}" notes_file="${4:-}"
    [[ "$#" -eq 2 || ("$#" -eq 4 && "$flag" == "--notes" && -n "$notes_file") ]] || usage
    valid_tag "$tag"
    notes_file="${notes_file:-release-notes.md}"
    [[ "$notes_file" == /* ]] || notes_file="$PWD/$notes_file"
    cd "$(dirname "$0")/../.."
    checks "$tag" "$notes_file"
    ;;
  prev-tag)
    local tag="${2:-}"
    [[ "$#" -eq 2 ]] || usage
    valid_tag "$tag"
    prev_tag "$tag"
    ;;
  definitions-tag)
    local tag="${2:-}"
    [[ "$#" -eq 2 ]] || usage
    valid_tag "$tag"
    definitions_tag "$tag"
    ;;
  published-tag)
    local tag="${2:-}"
    [[ "$#" -eq 2 ]] || usage
    valid_tag "$tag"
    published_tag "$tag"
    ;;
  notes)
    local tag="${2:-}" out="${3:-}"
    [[ "$#" -eq 3 ]] || usage
    valid_tag "$tag"
    [[ "$out" == /* ]] || out="$PWD/$out"
    cd "$(dirname "$0")/../.."
    notes "$tag" "$out"
    ;;
  fragments)
    local tag="${2:-}"
    [[ "$#" -eq 2 ]] || usage
    valid_tag "$tag"
    cd "$(dirname "$0")/../.."
    TAG="$tag"
    VERSION="${tag#v}"
    check_changelog_fragments
    ;;
  release-date)
    local tag="${2:-}"
    [[ "$#" -eq 2 ]] || usage
    valid_tag "$tag"
    cd "$(dirname "$0")/../.."
    release_date "${tag#v}"
    ;;
  support-end)
    local date="${2:-}"
    [[ "$#" -eq 2 ]] || usage
    support_end "$date" || {
      echo "::error::plan: '$date' is not a YYYY-MM-DD date" >&2
      exit 1
    }
    ;;
  --self-test)
    [[ "$#" -eq 1 ]] || usage
    self_test
    ;;
  *) usage ;;
  esac
}

main "$@"

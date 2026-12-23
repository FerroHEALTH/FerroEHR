#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Every image of another FerroHEALTH product this repository pins, compared
# with that product's latest release. Dependabot does not read a pin by tag
# and digest in a table or a launcher, and scripts/checks/versions.sh, where
# it holds two files to one pin, cannot tell you that the product shipped a
# newer release, which is what this reads. No specification governs this:
# our own design, after FerroBRIDGE's lane of the same name.
#
#   scripts/checks/pin-freshness.sh
#   scripts/checks/pin-freshness.sh --tools
#   scripts/checks/pin-freshness.sh --self-test
#
# `--tools` reads every CI tool pin instead: a tool taiki-e/install-action
# installs against the newest version the manifest of the pinned action
# release lists, a pin that manifest does not list (it installs through the
# action's cargo-binstall fallback) as stale too (FerroPIX #921), and a
# digest-pinned tool image against its project's newest release.
#
# Reads every `ghcr.io/ferrohealth/<image>:<tag>@sha256:<digest>` reference
# in docs/VERSIONS.md, the compose files, the hosted sandbox and the Helm chart, the product that publishes the image, that
# product's newest stable GitHub release, and the digest of the image index
# GHCR serves for its tag. A release whose image is not published yet is
# reported PENDING. A line that carries a pin and `held: <reason>` records
# why the pin stays behind; such a pin is reported HELD and never counts as
# stale. Needs an authenticated `gh`, awk, curl and jq. `--self-test` runs
# the readers and the verdicts over fixtures and needs no network.
#
# Exit 0 when every pin is current or held, 1 when at least one is behind
# (each such line starts with STALE), 2 when a release or a digest could not
# be read, so a network failure never reads as a fresh pin.
set -euo pipefail
cd "$(dirname "$0")/../.."

# The images the other FerroHEALTH products publish, one
# "image<TAB>repository<TAB>release tag prefix" record per line: every image
# ships with a release of its repository, tagged the prefix and the version.
readonly FAMILY_IMAGES="\
ferrobridge	FerroBRIDGE	v
ferrobridge-console	FerroBRIDGE	v
ferroehr	FerroEHR	v
ferroehr-postgres	FerroEHR	v
ferroehr-viewer	FerroEHR	v
ferrofed	FerroFED	v
ferrofed-console	FerroFED	v
ferropix	FerroPIX	v
ferropix-console	FerroPIX	v
ferrosmart	FerroSMART	ferrosmart-v
ferrosmart-console	FerroSMART	ferrosmart-v
ferroterm	FerroTERM	v
ferroterm-console	FerroTERM	v
ferroterm-sync	FerroTERM	v"
# A product image pin more releases behind than this is priority High.
readonly MAX_BEHIND=2
readonly GHCR_INDEX='application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json'

# family_pins FILE...: one "image<TAB>tag<TAB>digest<TAB>files<TAB>held reason"
# record per distinct `ghcr.io/ferrohealth/<image>:<tag>@sha256:<digest>`
# reference in FILE, sorted, with the files that carry it joined by ", " and
# the text after a `held:` on a line that carries it, up to a cell boundary.
family_pins() {
  awk '
    {
      line = $0; held = ""
      if (match(line, /held: *[^|]*/)) {
        held = substr(line, RSTART, RLENGTH); sub(/^held: */, "", held); sub(/[ \t]+$/, "", held)
      }
      while (match(line, /ghcr\.io\/ferrohealth\/[a-z0-9-]+:[A-Za-z0-9._-]+@sha256:[0-9a-f]{64}/)) {
        ref = substr(line, RSTART + 20, RLENGTH - 20); line = substr(line, RSTART + RLENGTH)
        name = ref; sub(/:.*$/, "", name)
        tag = ref; sub(/^[^:]*:/, "", tag); sub(/@.*$/, "", tag)
        digest = ref; sub(/^.*@/, "", digest)
        key = name "\t" tag "\t" digest
        if (!(key in files)) { files[key] = FILENAME; keys[++n] = key }
        else if (index(", " files[key] ", ", ", " FILENAME ", ") == 0) { files[key] = files[key] ", " FILENAME }
        if (held != "" && !(key in reason)) reason[key] = held
      }
    }
    END { for (i = 1; i <= n; i++) print keys[i] "\t" files[keys[i]] "\t" reason[keys[i]] }
  ' "$@" | LC_ALL=C sort
}

# family_newest PREFIX: the highest stable version among the release tags on
# stdin that read PREFIX followed by a dotted version, without the prefix.
family_newest() {
  local prefix="$1"
  awk -v prefix="$prefix" '
    index($0, prefix) == 1 {
      version = substr($0, length(prefix) + 1)
      if (version ~ /^[0-9]+(\.[0-9]+)*$/) print version
    }' | sort -V | tail -n 1
}

# family_behind PREFIX PINNED: how many of the release tags on stdin that read
# PREFIX followed by a dotted version are newer than the version PINNED.
family_behind() {
  local prefix="$1" pinned="$2"
  { printf '%s%s\n' "$prefix" "$pinned"; cat; } | awk -v prefix="$prefix" '
    index($0, prefix) == 1 {
      version = substr($0, length(prefix) + 1)
      if (version ~ /^[0-9]+(\.[0-9]+)*$/) print version
    }' | sort -uV | awk -v pinned="$pinned" 'found { n++ } $0 == pinned { found = 1 } END { print n + 0 }'
}

# family_verdict IMAGE PINNED_TAG PINNED_DIGEST FILES HELD REPO RELEASE_TAG
# VERSION DIGEST BEHIND: the line one product image pin gets against the latest
# release of REPO, tagged RELEASE_TAG for VERSION, whose image index GHCR
# serves at DIGEST. A pin at the latest version and digest is current; a pin
# behind it is STALE, or HELD when its line records a reason.
family_verdict() {
  local image="$1" pinned_tag="$2" pinned_digest="$3" files="$4" held="$5"
  local repo="$6" release_tag="$7" version="$8" digest="$9" behind="${10}" priority=""
  # More than two releases behind, a stack runs faults the product corrected
  # long ago: such a pin is current-focus work. Our own design.
  [[ "$behind" -le "$MAX_BEHIND" ]] || priority=", priority High"
  local release="https://github.com/FerroHEALTH/$repo/releases/tag/$release_tag"
  if [[ "$pinned_tag" = "$version" && "$pinned_digest" = "$digest" ]]; then
    printf 'current    ghcr.io/ferrohealth/%s %s (%s %s; %s)\n' "$image" "$pinned_tag" "$repo" "$release_tag" "$files"
  elif [[ -n "$held" ]]; then
    printf 'HELD       ghcr.io/ferrohealth/%s: pinned %s in %s, latest release %s %s, held: %s\n' \
      "$image" "$pinned_tag" "$files" "$repo" "$release_tag" "$held"
  elif [[ "$pinned_tag" = "$version" ]]; then
    printf 'STALE      ghcr.io/ferrohealth/%s: pinned %s@%s in %s, but GHCR serves the index of %s at %s now (%s)\n' \
      "$image" "$pinned_tag" "$pinned_digest" "$files" "$version" "$digest" "$release"
  else
    printf 'STALE      ghcr.io/ferrohealth/%s: pinned %s in %s, latest release %s %s, %s release(s) behind%s (%s) at %s@%s; check the Upgrade notes, Changed and Removed sections of every %s release after %s for configuration the pin moves with (https://github.com/FerroHEALTH/%s/releases)\n' \
      "$image" "$pinned_tag" "$files" "$repo" "$release_tag" "$behind" "$priority" "$release" "$version" "$digest" "$repo" "$pinned_tag" "$repo"
  fi
}

# ghcr_digest IMAGE TAG: the digest of the image index GHCR serves for
# ghcr.io/ferrohealth/IMAGE:TAG, read anonymously, or nothing when the tag is
# not published; fails when the registry could not be read.
ghcr_digest() {
  local image="$1" tag="$2" token headers status
  token="$(curl --proto '=https' --tlsv1.2 -fsS \
    "https://ghcr.io/token?scope=repository:ferrohealth/$image:pull" | jq -er .token)" || return 1
  headers="$(curl --proto '=https' --tlsv1.2 -sS -I -H "Authorization: Bearer $token" \
    -H "Accept: $GHCR_INDEX" "https://ghcr.io/v2/ferrohealth/$image/manifests/$tag" | tr -d '\r')" || return 1
  status="$(awk 'NR == 1 { print $2 }' <<< "$headers")"
  case "$status" in
    200) awk 'tolower($1) == "docker-content-digest:" { print $2 }' <<< "$headers" | grep -E '^sha256:[0-9a-f]{64}$' ;;
    404) ;;
    *) return 1 ;;
  esac
}

# family_check FILE...: compares every product image pin of FILE with the
# latest release of the product that publishes it; images of SELF_REPO are
# this repository's own and are skipped. Sets stale and unreadable.
family_check() {
  local pins image tag digest files held record repo prefix tags version newest line
  pins="$(family_pins "$@")"
  while IFS=$'\t' read -r image tag digest files held; do
    [[ -n "$image" ]] || continue
    record="$(awk -F'\t' -v want="$image" '$1 == want { print $2 "\t" $3; exit }' <<< "$FAMILY_IMAGES")"
    repo="${record%%$'\t'*}"
    prefix="${record#*$'\t'}"
    if [[ -z "$repo" ]]; then
      printf 'UNREADABLE ghcr.io/ferrohealth/%s: pinned in %s, but no product of FAMILY_IMAGES publishes it\n' "$image" "$files"
      unreadable=1
      continue
    fi
    [[ "$repo" != "$SELF_REPO" ]] || continue
    if ! tags="$(gh api --paginate "repos/FerroHEALTH/$repo/releases?per_page=100" \
      --jq '.[] | select(.draft == false and .prerelease == false) | .tag_name' 2>&1)"; then
      printf 'UNREADABLE ghcr.io/ferrohealth/%s: could not read the releases of FerroHEALTH/%s (%s)\n' "$image" "$repo" "$tags"
      unreadable=1
      continue
    fi
    version="$(family_newest "$prefix" <<< "$tags")"
    if [[ -z "$version" ]]; then
      printf 'UNREADABLE ghcr.io/ferrohealth/%s: FerroHEALTH/%s has no release tagged %s<version>\n' "$image" "$repo" "$prefix"
      unreadable=1
      continue
    fi
    if ! newest="$(ghcr_digest "$image" "$version")"; then
      printf 'UNREADABLE ghcr.io/ferrohealth/%s: could not read the digest of %s from GHCR\n' "$image" "$version"
      unreadable=1
      continue
    fi
    if [[ -z "$newest" ]]; then
      printf 'PENDING    ghcr.io/ferrohealth/%s: pinned %s in %s, latest release %s %s%s has no published image yet\n' \
        "$image" "$tag" "$files" "$repo" "$prefix" "$version"
      continue
    fi
    line="$(family_verdict "$image" "$tag" "$digest" "$files" "$held" "$repo" "$prefix$version" "$version" "$newest" \
      "$(family_behind "$prefix" "$tag" <<< "$tags")")"
    printf '%s\n' "$line"
    [[ "$line" != STALE* ]] || stale=1
  done <<< "$pins"
}

# The files whose product image pins this reads, and the repository whose
# own images it skips.
readonly FAMILY_SOURCES=(docs/VERSIONS.md docker-compose.yml docker-compose.ferrosmart.yml docker-compose.terminology.yml docker/sut-ferroehr.yml deploy/hosted/docker-compose.yml deploy/helm/ferroehr/Chart.yaml)
readonly SELF_REPO=FerroEHR

# Runs the readers and the verdicts over fixtures, with no network, and
# checks that every source file names at least one product image pin.
# One "image<TAB>upstream repository" record per line: a CI tool run from its
# official image, pinned by tag and digest, read against the project's newest
# release by --tools.
readonly WATCHED_IMAGES="\
rhysd/actionlint	rhysd/actionlint
fsfe/reuse	fsfe/reuse-tool"

# --- CI tool pins (--tools) ----------------------------------------------------

# The workflow and composite-action files whose CI tool pins are read.
tool_files() {
  find .github/workflows .github/actions -type f \( -name '*.yml' -o -name '*.yaml' \) 2>/dev/null | LC_ALL=C sort
}

# install_action_pins FILE...: one "tool<TAB>version<TAB>commit<TAB>files"
# record per literal `tool@version` a taiki-e/install-action step installs,
# with the files that carry it joined by ", ". A version written as a workflow
# expression is read where its value is defined, not here.
install_action_pins() {
  awk '
    FNR == 1 { commit = "" }
    /uses: taiki-e\/install-action@[0-9a-f]+/ {
      commit = $0; sub(/.*install-action@/, "", commit); sub(/[^0-9a-f].*/, "", commit)
    }
    /^[ \t]*tool:/ && commit != "" {
      line = $0; sub(/^[ \t]*tool:[ \t]*/, "", line); n = split(line, tools, /[ ,]+/)
      for (i = 1; i <= n; i++) {
        if (tools[i] !~ /^[A-Za-z0-9_-]+@[0-9][0-9A-Za-z.+-]*$/) continue
        at = index(tools[i], "@")
        key = substr(tools[i], 1, at - 1) "\t" substr(tools[i], at + 1) "\t" commit
        if (!(key in files)) { files[key] = FILENAME; keys[++k] = key }
        else if (index(", " files[key] ", ", ", " FILENAME ", ") == 0) files[key] = files[key] ", " FILENAME
      }
    }
    END { for (i = 1; i <= k; i++) print keys[i] "\t" files[keys[i]] }' "$@" | LC_ALL=C sort
}

# manifest_verdict TOOL PINNED COMMIT FILES: the line one install-action pin
# gets against the manifest of taiki-e/install-action at COMMIT read on stdin.
manifest_verdict() {
  local tool="$1" pinned="$2" commit="$3" files="$4" manifest latest listed
  manifest="$(cat)"
  if ! latest="$(jq -er '.latest.version | select(type == "string" and length > 0)' <<< "$manifest" 2>/dev/null)"; then
    printf 'UNREADABLE %s: the manifest of taiki-e/install-action@%s names no latest version\n' "$tool" "$commit"
    return
  fi
  listed="$(jq -r --arg v "$pinned" 'has($v)' <<< "$manifest")"
  if [[ "$listed" != true ]]; then
    printf 'STALE      %s: pinned %s, which the manifest of taiki-e/install-action@%s does not list, so the action installs it through its cargo-binstall fallback (%s)\n' \
      "$tool" "$pinned" "$commit" "$files"
  elif [[ "$pinned" != "$latest" ]]; then
    printf 'STALE      %s: pinned %s, the manifest of taiki-e/install-action@%s lists %s (%s)\n' "$tool" "$pinned" "$commit" "$latest" "$files"
  else
    printf 'current    %s %s (the manifest of taiki-e/install-action@%s; %s)\n' "$tool" "$pinned" "$commit" "$files"
  fi
}

# image_tags IMAGE FILE...: every tag a digest-pinned reference to IMAGE
# carries in FILE, one per line, sorted and unique.
image_tags() {
  local image="$1"
  shift
  grep -ohE "(^|[^A-Za-z0-9./-])${image//./\\.}:[A-Za-z0-9._-]+@sha256:[0-9a-f]{64}" "$@" 2>/dev/null \
    | sed -E "s|.*${image//./\\.}:([^@]+)@.*|\1|" | LC_ALL=C sort -u
}

# The newest release tag of the GitHub repository $1.
newest_release() {
  local repo="$1"
  gh api "repos/$repo/releases/latest" --jq '.tag_name'
}

# Reads every CI tool pin: a tool taiki-e/install-action installs against the
# newest version the manifest of the pinned action release lists (FerroPIX
# #921), and a digest-pinned tool image against the newest release of the
# project that publishes it. Sets stale and unreadable.
tools_check() {
  local tool pinned commit files manifest code image repo tag newest line f
  local -a scanned=()
  while IFS= read -r f; do scanned+=("$f"); done < <(tool_files)
  while IFS=$'\t' read -r tool pinned commit files; do
    [[ -n "$tool" ]] || continue
    manifest="$(mktemp)"
    code="$(curl --proto '=https' --tlsv1.2 -sS -o "$manifest" -w '%{http_code}' \
      "https://raw.githubusercontent.com/taiki-e/install-action/$commit/manifests/$tool.json" 2>&1)" || true
    case "$code" in
      200) line="$(manifest_verdict "$tool" "$pinned" "$commit" "$files" < "$manifest")" ;;
      # NOTE: install-action README, "Supported tools": a tool without a manifest installs through the fallback.
      404) line="$(printf 'STALE      %s: pinned %s, but taiki-e/install-action@%s has no manifest for it, so the action installs it through its cargo-binstall fallback (%s)' \
        "$tool" "$pinned" "$commit" "$files")" ;;
      *) line="$(printf 'UNREADABLE %s: could not read its manifest at taiki-e/install-action@%s (%s)' "$tool" "$commit" "$code")" ;;
    esac
    rm "$manifest"
    printf '%s\n' "$line"
    case "$line" in
      STALE*) stale=1 ;;
      UNREADABLE*) unreadable=1 ;;
      *) ;; # current: nothing to report
    esac
  done < <(install_action_pins "${scanned[@]}")
  while IFS=$'\t' read -r image repo; do
    [[ -n "$image" ]] || continue
    while read -r tag; do
      [[ -n "$tag" ]] || continue
      if ! newest="$(newest_release "$repo" 2>&1)"; then
        printf 'UNREADABLE %s: could not read the newest release of %s (%s)\n' "$image" "$repo" "$newest"
        unreadable=1
        continue
      fi
      if [[ "${tag#v}" = "${newest#v}" ]]; then
        printf 'current    %s %s (https://github.com/%s/releases)\n' "$image" "$tag" "$repo"
      else
        printf 'STALE      %s: pinned %s, newest upstream release %s (https://github.com/%s/releases/tag/%s)\n' "$image" "$tag" "$newest" "$repo" "$newest"
        stale=1
      fi
    done < <(image_tags "$image" "${scanned[@]}")
  done <<< "$WATCHED_IMAGES"
}

# Runs the tool-pin readers over fixtures, with no network.
tools_self_test() {
  local failures=0 scratch got
  check() {
    local want="$1" got="$2" case_name="$3"
    if [[ "$got" != "$want" ]]; then
      printf 'pin-freshness: self-test: %s gave "%s", wanted "%s"\n' "$case_name" "$got" "$want" >&2
      failures=$((failures + 1))
    fi
  }
  scratch="$(mktemp -d)"
  # shellcheck disable=SC2016 # the fixture holds a workflow expression, unexpanded on purpose
  printf '%s\n' '      - uses: taiki-e/install-action@1111111111111111111111111111111111111111 # v2.0.0' \
    '        with:' '          tool: zizmor@1.2.3,shellcheck@0.11.0' \
    '      - uses: taiki-e/install-action@2222222222222222222222222222222222222222 # v2.0.1' \
    '        with:' '          tool: cargo-deny@0.22.1' '          fallback: none' \
    '      - uses: taiki-e/install-action@2222222222222222222222222222222222222222 # v2.0.1' \
    '        with:' '          tool: cargo-nextest,cargo-semver-checks@${{ steps.pin.outputs.version }}' \
    '        run: docker run --rm rhysd/actionlint:1.7.12@sha256:0000000000000000000000000000000000000000000000000000000000000000' \
    >"$scratch/a.yml"
  printf '%s\n' '      - uses: taiki-e/install-action@2222222222222222222222222222222222222222 # v2.0.1' \
    '        with:' '          tool: cargo-deny@0.22.1' >"$scratch/b.yml"
  got="$(install_action_pins "$scratch/a.yml" "$scratch/b.yml" | cut -f1-3 | paste -sd ' ' -)"
  check "cargo-deny	0.22.1	2222222222222222222222222222222222222222 shellcheck	0.11.0	1111111111111111111111111111111111111111 zizmor	1.2.3	1111111111111111111111111111111111111111" \
    "$got" "the literal pins of two workflows"
  got="$(install_action_pins "$scratch/a.yml" "$scratch/b.yml" | awk -F'\t' '$1 == "cargo-deny" { print $4 }')"
  check "$scratch/a.yml, $scratch/b.yml" "$got" "the files of one pin"
  check 1.7.12 "$(image_tags rhysd/actionlint "$scratch/a.yml")" "the tag of a digest-pinned image"
  local manifest='{"latest":{"version":"0.22.1"},"0.22":{"version":"0.22.1"},"0.22.1":{},"0.22.0":{}}'
  got="$(manifest_verdict cargo-deny 0.22.1 c f <<< "$manifest")"
  check current "${got%% *}" "a pin at the manifest's latest version"
  got="$(manifest_verdict cargo-deny 0.22.0 c f <<< "$manifest")"
  check STALE "${got%% *}" "a pin behind the manifest's latest version"
  got="$(manifest_verdict cargo-deny 0.22.3 c f <<< "$manifest")"
  case "$got" in *"does not list"*) ;; *) check "a pin the manifest does not list" "$got" "a pin outside the manifest" ;; esac
  got="$(manifest_verdict cargo-deny 0.22.1 c f <<< 'not json')"
  check UNREADABLE "${got%% *}" "a manifest that is no JSON"
  rm "$scratch/a.yml" "$scratch/b.yml"
  rmdir "$scratch"
  [[ "$failures" -eq 0 ]]
}

self_test() {
  local failures=0 got source
  expect() {
    local expected="$1" actual="$2" case_label="$3"
    if [[ "$actual" != "$expected" ]]; then
      printf 'pin-freshness: self-test: %s gave "%s", wanted "%s"\n' "$case_label" "$actual" "$expected" >&2
      failures=$((failures + 1))
    fi
  }
  local fixture d1 d2
  fixture="$(mktemp)"
  d1="sha256:$(printf '1%.0s' {1..64})"
  d2="sha256:$(printf '2%.0s' {1..64})"
  printf '%s\n' \
    "| A | \`ghcr.io/ferrohealth/ferroterm:0.4.2@$d1\` | x |" \
    "    image: \${FERROPIX_IMAGE:-ghcr.io/ferrohealth/ferropix:0.0.26@$d2}  # held: the PIX configuration" \
    "| B | \`ghcr.io/ferrohealth/ferroterm:0.4.2@$d1\` | y |" \
    "    image: ghcr.io/ferrohealth/ferrobridge:\${FERROBRIDGE_VERSION:-0.0.27}" > "$fixture"
  got="$(family_pins "$fixture" | cut -f1,2,5 | tr '\t' ' ' | paste -sd ';' -)"
  expect "ferropix 0.0.26 the PIX configuration;ferroterm 0.4.2 " "$got" "the product image pins of a file"
  got="$(family_pins "$fixture" "$fixture" | awk -F'\t' '$1 == "ferroterm" { print $4 }')"
  expect "$fixture" "$got" "a file named once for a pin it carries twice"
  rm -f "$fixture"
  got="$(printf '%s\n' v0.0.9 v0.0.10 v0.0.11-rc1 ferrohealth-smart-v0.33.1 | family_newest v)"
  expect "0.0.10" "$got" "the newest stable release of a v-tagged product"
  got="$(printf '%s\n' ferrohealth-smart-v0.33.1 ferrosmart-v0.3.0 ferrosmart-v0.2.0 | family_newest ferrosmart-v)"
  expect "0.3.0" "$got" "the newest server release among crate releases"
  got="$(family_verdict ferroterm 0.4.7 "$d1" f "" FerroTERM v0.4.7 0.4.7 "$d1" 0 | cut -c1-10)"
  expect "current   " "$got" "a pin at the latest release and digest"
  got="$(family_verdict ferroterm 0.4.7 "$d1" f "" FerroTERM v0.4.7 0.4.7 "$d2" 0 | cut -c1-10)"
  expect "STALE     " "$got" "a pin whose tag now serves another digest"
  got="$(printf '%s\n' v0.0.9 v0.0.10 v0.0.12-rc1 v0.0.11 v0.0.8 | family_behind v 0.0.9)"
  expect 2 "$got" "the releases newer than a pin"
  got="$(printf '%s\n' v0.0.9 v0.0.10 | family_behind v 0.0.7)"
  expect 2 "$got" "the releases newer than a pin whose own release is gone"
  got="$(family_verdict ferroterm 0.4.5 "$d1" f "" FerroTERM v0.4.7 0.4.7 "$d2" 2)"
  case "$got" in *"2 release(s) behind ("*) ;; *) expect "no priority" "$got" "a pin two releases behind" ;; esac
  got="$(family_verdict ferroterm 0.4.4 "$d1" f "" FerroTERM v0.4.7 0.4.7 "$d2" 3)"
  case "$got" in *"3 release(s) behind, priority High ("*) ;; *) expect "priority High" "$got" "a pin three releases behind" ;; esac
  got="$(family_verdict ferroterm 0.4.2 "$d1" f "" FerroTERM v0.4.7 0.4.7 "$d2" 5)"
  case "$got" in
    "STALE      ghcr.io/ferrohealth/ferroterm: pinned 0.4.2 in f, latest release FerroTERM v0.4.7, 5 release(s) behind"*"Upgrade notes"*) ;;
    *) expect "a STALE line naming the release and the upgrade notes" "$got" "a pin behind the latest release" ;;
  esac
  got="$(family_verdict ferroterm 0.4.2 "$d1" f "a reason" FerroTERM v0.4.7 0.4.7 "$d2" 5 | cut -c1-10)"
  expect "HELD      " "$got" "a held pin behind the latest release"
  for source in "${FAMILY_SOURCES[@]}"; do
    got="$(family_pins "$source" | wc -l | tr -d ' ')"
    [[ "$got" -gt 0 ]] || expect "at least one pin" "none" "the product image pins of $source"
  done
  tools_self_test || failures=$((failures + 1))
  if [[ "$failures" -gt 0 ]]; then
    echo "pin-freshness: self-test: $failures check(s) failed" >&2
    exit 1
  fi
  echo "pin-freshness: self-test passed"
}

case "${1:-}" in
  "") ;;
  --self-test)
    self_test
    exit 0
    ;;
  --tools)
    stale=0
    unreadable=0
    tools_check
    [[ "$unreadable" -eq 0 ]] || exit 2
    exit "$stale"
    ;;
  *)
    echo "usage: scripts/checks/pin-freshness.sh [--tools | --self-test]" >&2
    exit 2
    ;;
esac

stale=0
unreadable=0
family_check "${FAMILY_SOURCES[@]}"
# Each family script pinned in docs/VERSIONS.md, against the newest commit of
# its master for that path (scripts/checks/family-scripts.sh --stale).
family_code=0
family_out="$(bash scripts/checks/family-scripts.sh --stale)" || family_code=$?
[[ -z "$family_out" ]] || printf '%s\n' "$family_out"
case "$family_code" in
  0) ;;
  1) stale=1 ;;
  *) unreadable=1 ;;
esac

[[ "$unreadable" -eq 0 ]] || exit 2
exit "$stale"

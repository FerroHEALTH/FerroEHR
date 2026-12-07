#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Rerun the published-image vulnerability scan locally: the scan the image
# gates run, in configuration and in the image reference they pass. Trivy over
# `trivy.yaml` (HIGH/CRITICAL floor, ignore-unfixed, `.trivyignore.yaml`) with
# every OpenVEX document under security/vex/ applied.
#
# THE IMAGE REFERENCE (#7143). Every CI scan of a published image names it as
# `ghcr.io/<owner>/<image>@sha256:<index digest>` and picks the variant with
# `--platform linux/amd64` or `--platform linux/arm64`:
#
#   image-scan.yml, the gate     the digest `:latest` resolves to, both platforms
#   image-scan.yml, the record   the digests of `:latest` and `:main`, both
#                                platforms, through vulnerability-record.sh
#   scan-and-tag.yml             the app and viewer digests the build pushed,
#                                both platforms (TRIVY_PLATFORM)
#   release.yml, the record      the digests the release pushed, both platforms
#
# This script resolves the tag to its index digest the same way and passes
# the same reference, read from the registry, so its count for a digest is the
# count those lanes report for it. The digest is printed with each count.
#
# Trivy names a scanned image by the registry digests it read the image
# under, and a `pkg:oci/<image>` product in the VEX documents binds to that
# name. A local image or a saved archive carries no registry digest
# (`Metadata.RepoDigests` is empty in the report), so no `pkg:oci/` statement
# binds to it. Measured 2026-12-07 with Trivy 0.73.0 on 6.0.0-rc4's
# `ferroehr` for linux/amd64: the registry forms (tag, index digest, platform
# digest) all reported 0 with the documents, and the same image saved from
# podman reported CVE-2026-107494 and CVE-2026-124709. So `--candidate` below
# applies no statement, as the `ferroehr-postgres` scan of scan-and-tag.yml,
# which builds a local image, applies none.
#
# Modes:
#
#   scripts/security/scan-images.sh
#       scan the three PUBLISHED images at ghcr.io (tag $SCAN_TAG, default
#       `latest`, resolved to its index digest), BOTH platform variants each
#       (the published index is dual-arch and trivy reads one variant per
#       invocation, #2412): the gate's verdict on demand.
#
#   scripts/security/scan-images.sh --candidate IMAGE [IMAGE...]
#       scan locally built or explicitly named image refs instead: the fix
#       loop for a finding, rebuild, scan the candidate, merge only at 0.
#       A local candidate is single-platform by construction (whatever the
#       builder produced); build per-arch to cover both. No `pkg:oci/` VEX
#       statement applies to a local image (above), so a candidate reports
#       every finding those statements judge.
#       e.g.  docker build -t ferroehr-postgres:candidate docker/postgres/
#             scripts/security/scan-images.sh --candidate ferroehr-postgres:candidate
#
#   scripts/security/scan-images.sh --self-test
#       run both modes against stubs and check the reference, the platforms
#       and the VEX documents each scan is handed.
#
# Exit status: non-zero when any scanned image carries a fixable HIGH/CRITICAL
# finding the adjudications do not cover, the same red the gate shows.
# Remediation law: .claude/rules/image-security.md.
set -euo pipefail
cd "$(dirname "$0")/../.."

readonly REGISTRY=ghcr.io

# The digest of the image index `$1:$2` (repository without the registry):
# the registry's `Docker-Content-Digest` answer to a HEAD of the manifest,
# under an anonymous pull token (OCI Distribution Specification, "Pulling
# manifests"). CI reads the same value with `docker buildx imagetools inspect`.
index_digest() {
  local repo="$1" tag="$2" token digest
  token="$(curl -fsS "https://${REGISTRY}/token?scope=repository:${repo}:pull" | jq -r '.token // empty')"
  [[ -n "$token" ]] || { echo "no pull token for ${REGISTRY}/${repo}" >&2; return 2; }
  digest="$(curl -fsS -I -H "Authorization: Bearer ${token}" \
    -H 'Accept: application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json' \
    "https://${REGISTRY}/v2/${repo}/manifests/${tag}" |
    tr -d '\r' | sed -nE 's/^[Dd]ocker-[Cc]ontent-[Dd]igest: *(sha256:[0-9a-f]{64})$/\1/p')"
  [[ -n "$digest" ]] || { echo "${REGISTRY}/${repo}:${tag} answered no index digest" >&2; return 2; }
  echo "$digest"
}

scan_images() {
  # The lanes' own Trivy, so a local verdict is the lane's verdict.
  local pinned install_hint have
  pinned="$(bash scripts/security/install-trivy.sh --pinned)"
  install_hint="install it with scripts/security/install-trivy.sh $pinned <bindir> and put <bindir> on PATH"
  command -v trivy >/dev/null || { echo "trivy $pinned is required: $install_hint" >&2; exit 2; }
  have="$(trivy --version | sed -nE 's/^Version: *v?//p' | sed -n 1p)"
  [[ "$have" == "$pinned" ]] || { echo "trivy reports version '$have', the lanes pin $pinned: $install_hint" >&2; exit 2; }
  command -v jq >/dev/null || { echo "jq is required" >&2; exit 2; }

  local scan_tag="${SCAN_TAG:-latest}" owner="${OWNER:-ferrohealth}"

  # Each entry is "ref|platform"; an empty platform scans the ref as built.
  local -a targets=() source_args=()
  local ref image digest platform
  if [[ "${1:-}" = "--candidate" ]]; then
    shift
    [[ $# -ge 1 ]] || { echo "--candidate needs at least one image ref" >&2; exit 2; }
    for ref in "$@"; do
      targets+=("${ref}|")
    done
  elif [[ $# -gt 0 ]]; then
    echo "unknown argument: $1 (only --candidate IMAGE... or --self-test is accepted)" >&2
    exit 2
  else
    # A published image is read from the registry, never from a local copy.
    source_args=(--image-src remote)
    for image in ferroehr ferroehr-postgres ferroehr-viewer; do
      digest="$(index_digest "${owner}/${image}" "$scan_tag")"
      echo "── ${REGISTRY}/${owner}/${image}:${scan_tag} is ${digest}"
      for platform in linux/amd64 linux/arm64; do
        targets+=("${REGISTRY}/${owner}/${image}@${digest}|${platform}")
      done
    done
  fi

  # Every VEX document, exactly as the lanes pass them.
  local -a vex_args=()
  local doc
  for doc in security/vex/*.json; do
    [[ -e "$doc" ]] || continue
    vex_args+=(--vex "$doc")
  done

  local out_dir
  out_dir=$(mktemp -d)
  # shellcheck disable=SC2064 # expand now: $out_dir is local and gone at EXIT time
  trap "rm -rf '$out_dir'" EXIT

  local total=0 target safe report count
  local -a platform_args=()
  for target in "${targets[@]}"; do
    ref=${target%|*}
    platform=${target##*|}
    platform_args=()
    [[ -n "$platform" ]] && platform_args=(--platform "$platform")
    safe=$(printf '%s' "${ref}_${platform}" | tr '/:@' '___')
    report="$out_dir/${safe}.json"
    echo "── scanning ${ref} ${platform:-(as built)}"
    trivy image --skip-version-check --config trivy.yaml --scanners vuln \
      ${source_args[@]+"${source_args[@]}"} ${platform_args[@]+"${platform_args[@]}"} \
      ${vex_args[@]+"${vex_args[@]}"} -f json -o "$report" "$ref"
    count=$(jq '[.Results[]?.Vulnerabilities // [] | .[]] | length' "$report")
    if [[ "$count" -gt 0 ]]; then
      jq -r '.Results[]? | .Target as $t | (.Vulnerabilities // [])[]
             | "  \($t) | \(.PkgName) \(.InstalledVersion) \(.VulnerabilityID) \(.Severity) -> \(.FixedVersion)"' \
        "$report"
    fi
    echo "   findings: ${count}"
    total=$((total + count))
  done

  echo "total fixable HIGH/CRITICAL findings: ${total}"
  [[ "$total" -eq 0 ]]
}

# ── Self-test ────────────────────────────────────────────────────────────────
# Stub trivy and curl on PATH. The stub curl answers a token and an index
# digest; the stub trivy logs its arguments and reports no finding. The test
# reads the log for the reference and the flags each scan ran with.
self_test() {
  local dir fail=0 pinned vex_count
  local digest="sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
  dir="$(mktemp -d)"
  # shellcheck disable=SC2064 # expand now: $dir is local and gone at EXIT time
  trap "rm -rf '$dir'" EXIT
  mkdir -p "$dir/bin"
  pinned="$(bash scripts/security/install-trivy.sh --pinned)"
  cat >"$dir/bin/trivy" <<STUB
#!/usr/bin/env bash
if [[ "\$1" == --version ]]; then echo "Version: ${pinned}"; exit 0; fi
echo "\$*" >>"\$STUB_LOG"
out=""; prev=""; for a in "\$@"; do [[ "\$prev" == -o ]] && out="\$a"; prev="\$a"; done
echo '{"SchemaVersion":2,"Results":[]}' >"\$out"
STUB
  cat >"$dir/bin/curl" <<STUB
#!/usr/bin/env bash
case "\$*" in
*/token\?*) echo '{"token":"t"}' ;;
*" -I "*) printf 'HTTP/2 200\r\ndocker-content-digest: ${digest}\r\n\r\n' ;;
*) exit 22 ;;
esac
STUB
  chmod +x "$dir/bin/trivy" "$dir/bin/curl"
  vex_count="$(find security/vex -maxdepth 1 -name '*.json' | wc -l | tr -d ' ')"

  expect() {
    local label="$1"
    shift
    if "$@"; then echo "  self-test: $label"; else echo "FAIL self-test: $label" >&2; fail=1; fi
  }
  scans_matching() {
    local want="$1" pattern="$2"
    [[ "$(grep -cE -- "$pattern" "$dir/log")" -eq "$want" ]]
  }
  every_scan_has_every_vex() {
    local line
    while IFS= read -r line; do
      [[ "$(grep -o -- '--vex ' <<<"$line" | wc -l | tr -d ' ')" -eq "$vex_count" ]] || return 1
    done <"$dir/log"
  }

  rm -f "$dir/log"
  STUB_LOG="$dir/log" PATH="$dir/bin:$PATH" SCAN_TAG=6.0.0 bash "$0" >/dev/null 2>&1 ||
    { echo "FAIL self-test: the published mode failed a clean scan" >&2; fail=1; }
  expect "six scans, three images on two platforms" scans_matching 6 '^image '
  expect "each scan names the index digest its tag resolved to" \
    scans_matching 6 "ghcr\.io/ferrohealth/ferroehr(-postgres|-viewer)?@${digest}\$"
  expect "no scan names the tag" scans_matching 0 ':6\.0\.0$'
  expect "three scans for linux/amd64" scans_matching 3 '--platform linux/amd64 '
  expect "three scans for linux/arm64" scans_matching 3 '--platform linux/arm64 '
  expect "every scan reads the registry" scans_matching 6 '--image-src remote '
  expect "every scan reads the gate's trivy.yaml" scans_matching 6 '--config trivy\.yaml '
  expect "every scan is handed every VEX document" every_scan_has_every_vex

  rm -f "$dir/log"
  STUB_LOG="$dir/log" PATH="$dir/bin:$PATH" bash "$0" --candidate local/x:candidate >/dev/null 2>&1 ||
    { echo "FAIL self-test: the candidate mode failed a clean scan" >&2; fail=1; }
  expect "a candidate is scanned once, as named" scans_matching 1 ' local/x:candidate$'
  expect "a candidate scan names no platform and no image source" scans_matching 0 '--platform|--image-src'

  [[ "$fail" -eq 0 ]] || exit 1
  echo "scan-images --self-test: OK"
}

case "${1:-}" in
--self-test)
  [[ "$#" -eq 1 ]] || { echo "--self-test takes no argument" >&2; exit 2; }
  self_test
  ;;
*) scan_images "$@" ;;
esac

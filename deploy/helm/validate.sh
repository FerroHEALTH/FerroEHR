#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# Validate the ferroehr Helm chart:
#   1. helm lint      — default + all-features value sets (must be clean)
#   2. helm template  — render both; assert the output is valid multi-doc YAML
#   3. security gate   — assert the Kubernetes Pod Security Standards
#                        "Restricted" fields are pinned on EVERY container of
#                        EVERY rendered workload — Deployment, Job and CronJob
#                        alike (runAsNonRoot, seccompProfile
#                        RuntimeDefault, drop ALL caps,
#                        allowPrivilegeEscalation:false), plus our
#                        readOnlyRootFilesystem hardening
#                        https://kubernetes.io/docs/concepts/security/pod-security-standards/
#   4. golden render   — compare against deploy/helm/golden/ (or --update it),
#                        under the helm version pinned in deploy/helm/.tool-versions
#                        (`helm template` output is NOT byte-stable across helm
#                        releases, so the goldens are only reproducible on the pin)
#   5. manifest schemas — every document of each render satisfies the Kubernetes
#                        schema of its kind (gates/manifest-schemas.sh, needs
#                        kubeconform: a note when absent, a failure in CI)
#   6. values schema   — assert values.schema.json REFUSES what it claims to
#                        (typos, wrong types, bad enums, out-of-range ports) and
#                        still ACCEPTS what must stay open (the server's own
#                        config vocabulary, a parent chart's `global`)
#   7. policy postures  — assert the two sanctioned NetworkPolicy ingress
#                        postures render with the source posture each of them
#                        claims (the absent-selector refusals themselves are
#                        step 8)
#   8. template refusals — every `fail` in templates/ is probed: the values that
#                        must be refused, the message asserted, and the
#                        ENUMERATION checked both ways, so a `fail` added with
#                        no probe fails this script
#   9. chart pins      — the `helm install … --version` pins in README.md and the
#                        book's Kubernetes page follow Chart.yaml's version
#                        (--update rewrites them)
#
# What it does NOT check is printed at the end of every run, and is not a
# footnote: every one of those properties has failed while this script was green
# (#2159 — all three overlays rendered, linted and matched their goldens while
# producing configurations the server refuses to start on). A green run here
# means the MANIFESTS are well-formed, hardened and unchanged. It says nothing
# about whether the deployment works.
#
# Usage:
#   deploy/helm/validate.sh            # validate (fails on lint/render/golden drift)
#   deploy/helm/validate.sh --update   # regenerate the golden renders, the chart
#                                     # README and the published chart-version
#                                     # pins, then validate
#
# No cluster is required, and no network beyond fetching the FerroPIX chart
# dependency Chart.lock pins and the Kubernetes schemas of step 5.
# The CI gate is the `helm-golden` job in .github/workflows/ci.yml.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
CHART_DIR="${SCRIPT_DIR}/ferroehr"
CI_DIR="${SCRIPT_DIR}/ci"
GOLDEN_DIR="${SCRIPT_DIR}/golden"
RELEASE_NAME="ferroehr"
NAMESPACE="ferroehr"

UPDATE=0
[[ "${1:-}" == "--update" ]] && UPDATE=1

red()   { printf '\033[31m%s\033[0m\n' "$*"; }
green() { printf '\033[32m%s\033[0m\n' "$*"; }
bold()  { printf '\033[1m%s\033[0m\n' "$*"; }

command -v helm >/dev/null 2>&1 || { red "helm not found on PATH"; exit 1; }
bold "helm: $(helm version --short)"

# The golden renders are byte-exact output of ONE helm version (see
# .tool-versions). A skewed helm produces a whitespace-only diff that reads as
# chart drift, so the skew is reported as itself instead.
PIN_FILE="${SCRIPT_DIR}/.tool-versions"
PINNED_HELM="$(sed -nE 's/^helm[[:space:]]+v?([0-9][^[:space:]]*)[[:space:]]*$/\1/p' "$PIN_FILE" | sed -n 1p)"
[[ -n "$PINNED_HELM" ]] || { red "no helm version declared in ${PIN_FILE}"; exit 1; }
ACTUAL_HELM="$(helm version --short | sed -E 's/^v?([0-9][^+]*).*$/\1/')"
GOLDEN_SKEW=0
if [[ "$ACTUAL_HELM" != "$PINNED_HELM" ]]; then
  GOLDEN_SKEW=1
  red "helm version skew: pinned ${PINNED_HELM} (${PIN_FILE}), running ${ACTUAL_HELM}"
fi

# The FerroPIX chart dependency (Chart.yaml), fetched into charts/ at the
# version and digest Chart.lock records. The one step that needs the network.
bold "helm dependency build"
helm dependency build "$CHART_DIR" >/dev/null

# The dependency chart is the one built for the FerroPIX release the values pin
# (#4392): a newer chart's defaults can carry keys an older image refuses, and
# an older chart's defaults keys a newer image refuses (FerroPIX 0.0.8 moved
# `server.public_base_url` to the top level).
pix_tag="$(yq -r '.ferropix.image.tag' "${CHART_DIR}/values.yaml")"
pix_chart="$(find "${CHART_DIR}/charts" -maxdepth 1 -name 'ferropix-*.tgz' 2>/dev/null | sort | sed -n 1p)"
[[ -n "$pix_chart" ]] || { red "no FerroPIX chart under ${CHART_DIR}/charts after helm dependency build"; exit 1; }
pix_app="$(helm show chart "$pix_chart" | yq -r '.appVersion')"
if [[ "$pix_app" != "$pix_tag" ]]; then
  red "the FerroPIX chart $(basename "$pix_chart") is built for FerroPIX ${pix_app}, while ferropix.image.tag pins ${pix_tag}: move the Chart.yaml dependency to the chart whose appVersion is ${pix_tag} (helm dependency update) with the pin"
  exit 1
fi
echo "  the FerroPIX chart $(basename "$pix_chart" .tgz) is built for the pinned FerroPIX ${pix_tag}"

# The value sets to validate: <label>:<values-file>
# The viewer overlay is here because its ABSENCE was a hole, not a saving:
# the viewer is the second pod-bearing workload, the restricted-profile gate is
# per-container, and until this line the gate never saw a render containing it.
# The chart's own docs claimed the gate checked both workloads; it could not.
declare -a CASES=(
  "default:${CI_DIR}/default-values.yaml"
  "all-features:${CI_DIR}/all-features-values.yaml"
  "basic-auth:${CI_DIR}/basic-auth-values.yaml"
  "viewer:${CI_DIR}/viewer-values.yaml"
  "terminology:${CI_DIR}/terminology-values.yaml"
  "bridge:${CI_DIR}/bridge-values.yaml"
  "bridge-hl7v2:${CI_DIR}/bridge-hl7v2-values.yaml"
  "audit-categories:${CI_DIR}/audit-categories-values.yaml"
  "server-tls:${CI_DIR}/server-tls-values.yaml"
  # The user-facing production overlay ships INSIDE the chart (#3678), so it is
  # rendered from there rather than from a ci/ copy that could drift from it, with
  # the one choice it leaves to the site.
  "production:${CHART_DIR}/values-production.yaml,${CI_DIR}/production-values.yaml"
)

# ── Rendered-manifest structure check (awk; there is no Python in this repo) ───
# WELL-FORMEDNESS is not checked here because it is already checked twice, by
# tools that must be present anyway — verified by feeding a deliberately broken
# template through both: `helm template` exits 1, and `helm lint` reports
# "unable to parse YAML: error converting YAML to JSON". Both run above.
#
# What those do NOT catch is a document that is valid YAML but not a Kubernetes
# object: a template rendering a bare map produces only a helm-lint WARNING and a
# successful `helm template` (verified the same way). So that is what this checks,
# and it is the coverage the previous PyYAML implementation uniquely added — kept
# rather than narrowed: every rendered document must carry a top-level
# `apiVersion` and `kind`, and at least one document must exist.
yaml_ok() {
  local file="$1"
  awk '
    function flush() {
      if (has_content) {
        docs++
        if (!has_api || !has_kind) {
          printf "  document %d (ending line %d) is missing %s%s\n", docs, NR,
                 (has_api ? "" : "apiVersion "), (has_kind ? "" : "kind") > "/dev/stderr"
          bad++
        }
      }
      has_content = 0; has_api = 0; has_kind = 0
    }
    /^---[[:space:]]*$/ { flush(); next }
    # A top-level key has no leading whitespace; comments and blanks are neither
    # content nor keys.
    /^[[:space:]]*$/ { next }
    /^[[:space:]]*#/ { next }
    { has_content = 1 }
    /^apiVersion:/ { has_api = 1 }
    /^kind:/       { has_kind = 1 }
    END {
      flush()
      if (docs == 0) { print "  no YAML documents rendered" > "/dev/stderr"; exit 1 }
      if (bad > 0)   { printf "  %d document(s) are not Kubernetes objects\n", bad > "/dev/stderr"; exit 1 }
      printf "  %d rendered document(s), each with apiVersion + kind\n", docs
    }
  ' "$file"
}


# ── Selector immutability: the one field that breaks `helm upgrade` ──────────
# A Deployment's spec.selector.matchLabels is IMMUTABLE
# (https://kubernetes.io/docs/concepts/workloads/controllers/deployment/), so a
# change here is not a diff to review — it is an upgrade that fails on every
# existing release with an error most operators read as a chart bug. The obvious
# way to separate the viewer's pods from the server's is to add `component` to
# the shared selectorLabels helper, which is exactly the change this forbids.
#
# Pinned as an explicit expectation rather than left to the golden diff: a
# golden churns for a dozen innocent reasons and this field must never move
# quietly among them.
# Run one gate program over a rendered manifest.
#
# `yq -o=json` turns the multi-document YAML into one JSON document per line
# and `jq -s` slurps them into an array, which is the shape every gate program
# expects. A gate prints one line per violation and nothing when clean, so the
# exit status is decided here rather than repeated in each program.
#
# yq and jq rather than a YAML parser in another language: this repository ships
# no Python (.claude/rules/rust-style.md §No Python).
gate_jq() {
  local file="$1" program="$2" out
  out="$(yq -o=json -I0 '.' "$file" | jq -s -r -f "$(dirname "$0")/gates/$program")" || return 1
  [[ -z "$out" ]] || { printf '%s\n' "$out" | sed 's/^/  /'; return 1; }
  return 0
}

assert_selector_stable() {
  local file="$1"
  gate_jq "$file" selector.jq || { red "  selector immutability gate FAILED for ${file}"; exit 1; }
  echo "  selector.matchLabels unchanged, and no selector matches two workloads"
}

# ── Restricted-profile gate: EVERY pod, control by control ───────────────────
# The Kubernetes Pod Security Standards "restricted" profile
# (https://kubernetes.io/docs/concepts/security/pod-security-standards/) is
# checked per CONTAINER, not by grepping the file. A substring search passes as
# soon as one container carries a field, so with two workloads in a render — the
# server and the optional viewer — a compliant server would vouch for a
# non-compliant viewer. That is compliance by luck, and this render is the only
# place it can be caught before a cluster refuses the pod.
assert_security() {
  local file="$1"
  gate_jq "$file" restricted.jq || { red "  restricted-profile gate FAILED for ${file}"; exit 1; }
  echo "  restricted profile satisfied by every pod in the render (per container)"
  echo "  pod isolation agrees across workloads, and every multi-replica workload spreads"
}

mkdir -p "$GOLDEN_DIR"
FAIL=0

# ── A refusal probe must carry a value no release can equal ──────────────────
# A version-shaped probe value is one a later bump can make the ACCEPTED value:
# `terminology.image.tag=0.1.4` stopped proving its refusal the day FerroTERM
# 0.1.4 became the chart's pin (#3476). So every probe value is a sentinel or
# malformed by construction, and this check refuses any `key=value` word whose
# value parses as a version, which keeps the class from coming back.
release_shaped_probe() {
  local probe="$1"
  local -a words
  local word hit=0
  read -r -a words <<<"$probe"
  for word in "${words[@]}"; do
    [[ "$word" == *=* ]] || continue
    if [[ "${word#*=}" =~ ^v?[0-9]+(\.[0-9]+)+([-+].*)?$ ]]; then
      red "  VERSION-SHAPED probe value: ${word} — a release can equal it, and then"
      red "  the probe renders instead of refusing. Use a value no release can carry."
      hit=1
    fi
  done
  return "$hit"
}

# ── Secret-leak gate: no credential may reach the ConfigMap ───────────────────
# Two halves, because there are two ways to get this wrong. (1) Every secret the
# chart CARRIES is set to a unique sentinel, which must appear in a Secret and in
# no ConfigMap — absence alone would also be satisfied by dropping the secret on
# the floor. (2) Every secret-bearing CONFIG key must be refused outright, so a
# future secret key cannot leak by default — the last probe is a key that does
# not exist in the server's config tree at all, which is what proves the guard
# classifies by name shape rather than from a list of today's keys.
secret_leak_gate() {
  bold "── secret-leak gate ─────────────────────────────────────"
  local leak_values="${CI_DIR}/secret-leak-values.yaml"
  local cm secrets misdelivered=0
  cm="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
        -f "$leak_values" -s templates/configmap.yaml)"
  secrets="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
        -f "$leak_values" -s templates/secret.yaml)"
  # No `mapfile`: it is bash 4+, and macOS ships bash 3.2 as /usr/bin/env bash.
  local -a sentinels=()
  while IFS= read -r sentinel; do
    sentinels+=("$sentinel")
  done < <(grep -oE 'SENTINEL_[A-Z0-9]+_[0-9a-f]{4}' "$leak_values" | sort -u)
  for sentinel in "${sentinels[@]}"; do
    if grep -qF -- "$sentinel" <<<"$cm"; then
      red "  LEAKED into the ConfigMap: ${sentinel}"
      misdelivered=1
    fi
    if ! grep -qF -- "$sentinel" <<<"$secrets"; then
      red "  NOT DELIVERED by any Secret: ${sentinel}"
      misdelivered=1
    fi
  done
  if [[ "$misdelivered" -eq 0 ]]; then
    echo "  all ${#sentinels[@]} carried secrets delivered by a Secret, none in the ConfigMap"
  else
    FAIL=1
  fi

  # ROUTED secrets: the chart carries each through a `secrets:` key, so a value
  # under `config:` is an operator mistake and must be refused BY NAME. The
  # value is the SENTINEL_PROBE literal, which no release can carry.
  local -a routed_paths=(
    "database.url"
    "audit.fhir_feed.endpoint.url"
    "record.signing.key_passphrase"
    "record.multimedia.s3.secret_access_key"
    "record.multimedia.azblob.account_key"
    "record.multimedia.azblob.sas_token"
    "record.multimedia.gcs.credential"
    "terminology.endpoint.credentials.oauth.client_secret"
    "auth.basic.users[0].password_hash"
  )
  local refused=0
  for path in "${routed_paths[@]}"; do
    local out
    if out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
              -f "${CI_DIR}/default-values.yaml" \
              --set-string "config.${path}=SENTINEL_PROBE" 2>&1)"; then
      red "  NOT REFUSED: config.${path} rendered instead of failing"
      refused=1
    elif ! grep -qF -- "config.${path}" <<<"$out"; then
      red "  config.${path} was refused, but the message does not name it:"
      echo "$out" | sed -n 1,3p
      refused=1
    fi
  done
  if [[ "$refused" -eq 0 ]]; then
    echo "  all ${#routed_paths[@]} routed secret paths refused, each naming its secrets: key"
  else
    FAIL=1
  fi

  # UNROUTED secrets: no `secrets:` key carries them, so the whole rendered TOML
  # must move into the Secret and NO ConfigMap may exist. The second path is not
  # a real server key at all — it is the deny-by-default probe, and it is what
  # proves the guard classifies by name shape rather than from a fixed list.
  # Nothing the server models is unroutable any more, so the only input that
  # reaches this branch is a secret-shaped key the config tree does not define —
  # which is exactly the deny-by-default case the branch exists for.
  local -a unrouted_paths=(
    "server.future_api_key"
    "server.future_account_key"
  )
  local moved=0
  for path in "${unrouted_paths[@]}"; do
    local render
    if ! render="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
                   -f "${CI_DIR}/default-values.yaml" \
                   --set-string "config.${path}=SENTINEL_PROBE" 2>&1)"; then
      red "  config.${path} failed to render; it should move the config into the Secret:"
      echo "$render" | sed -n 1,3p
      moved=1
      continue
    fi
    # This chart's ConfigMap; the FerroPIX dependency renders its own, and the
    # definitions ConfigMap carries only `.adls` and `.opt` files, never config.
    if [[ -n "$(yq -r 'select(.kind == "ConfigMap" and ((.metadata.labels["helm.sh/chart"] // "") | test("^ferropix-") | not) and (((.metadata.name | test("-definitions$")) and ((.data // {}) | keys | all_c(test("[.](adls|opt)$")))) | not)) | .metadata.name' <<<"$render")" ]]; then
      red "  config.${path}: a ConfigMap was still rendered"
      moved=1
    fi
    if ! grep -qF "SENTINEL_PROBE" <<<"$render"; then
      red "  config.${path}: the value vanished from the render entirely"
      moved=1
    fi
  done
  if [[ "$moved" -eq 0 ]]; then
    echo "  all ${#unrouted_paths[@]} unrouted secret paths delivered by Secret, with no ConfigMap"
  else
    FAIL=1
  fi

  # A BOOLEAN is never a credential, whatever its name: `api.cors.allow_credentials`
  # matches the secret-name shape and must still render into the ConfigMap,
  # leaving the configuration where an operator expects it (#7326).
  local flag_render flag_cm
  if ! flag_render="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
                      -f "${CI_DIR}/default-values.yaml" \
                      --set config.api.cors.allow_credentials=true 2>&1)"; then
    red "  config.api.cors.allow_credentials=true failed to render:"
    echo "$flag_render" | sed -n 1,3p
    FAIL=1
  else
    flag_cm="$(yq -r 'select(.kind == "ConfigMap" and ((.data // {}) | has("ferroehr.toml"))) | .data["ferroehr.toml"]' <<<"$flag_render")"
    if grep -qE '^[[:space:]]*allow_credentials = true$' <<<"$flag_cm"; then
      echo "  a boolean named like a secret (api.cors.allow_credentials) stays in the ConfigMap"
    else
      red "  config.api.cors.allow_credentials=true did not render into the ConfigMap's ferroehr.toml"
      FAIL=1
    fi
  fi
}
secret_leak_gate

# ── NetworkPolicy: the shipped ingress posture is a CHECKED claim ─────────────
# A NetworkPolicy rule with no `from`/`to` admits or permits EVERYTHING
# (https://kubernetes.io/docs/concepts/services-networking/network-policies/),
# while `kubectl get networkpolicy` and every prose summary of it read as
# default-deny. The absent-selector states are refused at render, and those
# refusals are probed with every other one in the refusal registry below.
#
# This gate is the other half, which a refusal gate alone never covers: the
# sanctioned paths must still render, AND the rendered policy must have the
# source posture claimed for it — the open default has no `from`, the narrowed
# one has one. Asserting the open default explicitly is not redundant with the
# golden: this is where the SHIPPED posture is a checked claim rather than
# whatever the template happens to emit.
#
# BOTH pod-bearing workloads are covered. The viewer carries the same ingress
# shape, and it is the HUMAN-facing surface — the §3 lesson applies here too: a
# gate that only ever saw the server's policy would let the viewer's regress
# while reporting the property as checked.
network_policy_gate() {
  bold "── NetworkPolicy ingress postures ───────────────────────"
  local base="${CI_DIR}/default-values.yaml" viewer="${CI_DIR}/viewer-values.yaml"
  local out values

  # The sanctioned postures, read back off the rendered policy — per workload.
  # <label>|<values file>|<policy name>|<the values key prefix>|<the template>
  local -a workloads=(
    "server|${base}|ferroehr|networkPolicy|templates/networkpolicy.yaml"
    "viewer|${viewer}|ferroehr-viewer|viewer.networkPolicy|templates/viewer.yaml"
  )
  local label name prefix template policy posture=0
  for case in "${workloads[@]}"; do
    label="$(cut -d'|' -f1 <<<"$case")"
    values="$(cut -d'|' -f2 <<<"$case")"
    name="$(cut -d'|' -f3 <<<"$case")"
    prefix="$(cut -d'|' -f4 <<<"$case")"
    template="$(cut -d'|' -f5 <<<"$case")"

    # The shipped posture: open, and saying so.
    if ! out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values" \
                -s "$template" 2>&1)"; then
      red "  ${label}: the shipped values no longer render at all:"
      printf '%s\n' "$out" | sed -n 1,4p
      posture=1
      continue
    fi
    policy="$(printf '%s' "$out" | yq -r "select(.kind == \"NetworkPolicy\" and .metadata.name == \"${name}\")")"
    if [[ -z "$policy" ]]; then
      red "  ${label}: no NetworkPolicy named ${name} in the render — this gate checked nothing"
      posture=1
      continue
    fi
    if [[ "$(printf '%s' "$policy" | yq -r '.spec.ingress[0] | has("from")')" != "false" ]]; then
      red "  ${label}: the shipped values render a \`from\` — update this gate and the book if that is the new posture"
      posture=1
    fi
    if [[ "$(printf '%s' "$policy" | yq -r '.metadata.annotations["kubernetes.io/description"]')" != *"from EVERY source"* ]]; then
      red "  ${label}: the open default no longer SAYS it admits every source in the object's description"
      posture=1
    fi

    # The hardened posture: refusal armed AND the peers reaching the policy.
    if ! out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values" \
                --set "${prefix}.ingressAllowAll=false" \
                --set "${prefix}.ingressFrom[0].namespaceSelector.matchLabels.kubernetes\\.io/metadata\\.name=ingress-nginx" \
                -s "$template" 2>&1)"; then
      red "  ${label}: a narrowed ingressFrom must render (it is the hardened path):"
      printf '%s\n' "$out" | sed -n 1,4p
      posture=1
      continue
    fi
    policy="$(printf '%s' "$out" | yq -r "select(.kind == \"NetworkPolicy\" and .metadata.name == \"${name}\")")"
    if [[ "$(printf '%s' "$policy" | yq -r '.spec.ingress[0].from[0].namespaceSelector.matchLabels["kubernetes.io/metadata.name"]')" != "ingress-nginx" ]]; then
      red "  ${label}: a narrowed ingressFrom rendered without reaching the policy's \`from\`"
      posture=1
    fi
  done
  if [[ "$posture" -eq 0 ]]; then
    echo "  server and viewer: the shipped default renders no \`from\` and says so; a set ingressFrom reaches the policy"
  else
    FAIL=1
  fi

  # ── FerroTERM: the one policy that is narrowed by DEFAULT ──────────────────
  # The two above ship an ingress rule with no `from` and say so. FerroTERM's
  # must NEVER be in that state: its caller is known (the CDR's pods), and a
  # published FHIR terminology endpoint answers $expand and $lookup to whoever
  # reaches it, which is the extraction the SNOMED CT Affiliate Licence's
  # clauses 2.2.4 and 2.7 are about. So this is asserted from both sides — the
  # rendered policy carries a `from` naming the CDR, and there is no key that
  # could remove it.
  local terminology="${CI_DIR}/terminology-values.yaml" narrowed=0
  if ! out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$terminology" \
              -s templates/terminology.yaml 2>&1)"; then
    red "  terminology: the shipped values no longer render at all:"
    printf '%s\n' "$out" | sed -n 1,4p
    narrowed=1
  else
    policy="$(printf '%s' "$out" | yq -r 'select(.kind == "NetworkPolicy" and .metadata.name == "ferroehr-terminology")')"
    if [[ -z "$policy" ]]; then
      red "  terminology: no NetworkPolicy named ferroehr-terminology in the render — this gate checked nothing"
      narrowed=1
    else
      if [[ "$(printf '%s' "$policy" | yq -r '.spec.ingress[0] | has("from")')" != "true" ]]; then
        red "  terminology: the ingress rule carries NO \`from\`, so it admits EVERY source to a terminology endpoint"
        narrowed=1
      fi
      if [[ "$(printf '%s' "$policy" | yq -r '.spec.ingress[0].from[0].podSelector.matchLabels["app.kubernetes.io/name"]')" != "ferroehr" ]]; then
        red "  terminology: the admitted peer is not the CDR's pods"
        narrowed=1
      fi
      if [[ "$(printf '%s' "$policy" | yq -r '.spec.egress | length')" != "1" ]]; then
        red "  terminology: egress is no longer DNS alone — FerroTERM opens no outbound connection of its own"
        narrowed=1
      fi
    fi
  fi
  # The absent open-everything BOOLEAN, asserted rather than assumed: the schema
  # refuses one, so no values file can reach the state the two policies above
  # ship through a flag. (A PEER that opens the port is a different route to the
  # same place and is closed in the schema instead — an empty peer and an empty
  # selector inside one are refused; schema_gate probes both.)
  if out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$terminology" \
            --set terminology.networkPolicy.ingressAllowAll=true 2>&1)"; then
    red "  terminology: terminology.networkPolicy.ingressAllowAll was ACCEPTED — an admit-everything key is exactly what this policy must not have"
    narrowed=1
  fi
  # And an operator's extra peer still reaches the rule, beside the CDR.
  if out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$terminology" \
            --set "terminology.networkPolicy.extraIngressFrom[0].namespaceSelector.matchLabels.kubernetes\\.io/metadata\\.name=ferrockm" \
            -s templates/terminology.yaml 2>&1)"; then
    policy="$(printf '%s' "$out" | yq -r 'select(.kind == "NetworkPolicy" and .metadata.name == "ferroehr-terminology")')"
    if [[ "$(printf '%s' "$policy" | yq -r '.spec.ingress[0].from[1].namespaceSelector.matchLabels["kubernetes.io/metadata.name"]')" != "ferrockm" ]]; then
      red "  terminology: extraIngressFrom rendered without reaching the policy's \`from\`"
      narrowed=1
    fi
  else
    red "  terminology: an extraIngressFrom peer must render:"
    printf '%s\n' "$out" | sed -n 1,4p
    narrowed=1
  fi
  if [[ "$narrowed" -eq 0 ]]; then
    echo "  terminology: ingress narrowed to the CDR's pods by default, no boolean opens it, egress is DNS alone, an extraIngressFrom peer is admitted as written (and an empty one is refused by the schema)"
  else
    FAIL=1
  fi

  # ── FerroBRIDGE: narrowed by CONSTRUCTION ─────────────────────────────────
  # A caller FerroBRIDGE admits acts on the CDR with its credential, every
  # caller once `bridge.config.auth.enabled` is false. Its policy
  # must carry exactly the operator's peers (an empty list is refused at render,
  # probed in the refusal registry), its egress must reach the CDR, FerroTERM and
  # DNS and nothing else by default, and no Ingress may be rendered for it.
  # The two policies it calls through must admit it: the CDR's once narrowed,
  # FerroTERM's always.
  local bridge="${CI_DIR}/bridge-values.yaml" fenced=0 render
  if ! render="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$bridge" 2>&1)"; then
    red "  bridge: the bridge overlay no longer renders at all:"
    printf '%s\n' "$render" | sed -n 1,4p
    fenced=1
  else
    policy="$(printf '%s' "$render" | yq -r 'select(.kind == "NetworkPolicy" and .metadata.name == "ferroehr-bridge")')"
    if [[ -z "$policy" ]]; then
      red "  bridge: no NetworkPolicy named ferroehr-bridge in the render — this gate checked nothing"
      fenced=1
    else
      if [[ "$(printf '%s' "$policy" | yq -r '.spec.ingress | length')" != "1" ]] \
         || [[ "$(printf '%s' "$policy" | yq -r '.spec.ingress[0].from | length')" != "1" ]] \
         || [[ "$(printf '%s' "$policy" | yq -r '.spec.ingress[0].from[0].podSelector.matchLabels["ferrobridge.example/client"]')" != "true" ]]; then
        red "  bridge: the ingress rule is not exactly the bridge.networkPolicy.ingressFrom peer the overlay names"
        fenced=1
      fi
      if [[ "$(printf '%s' "$policy" | yq -r '[.spec.egress[].to[].podSelector.matchLabels["app.kubernetes.io/name"] // "dns"] | join(",")')" != "ferroehr,ferroehr-terminology,dns" ]]; then
        red "  bridge: egress is no longer the CDR, FerroTERM and DNS"
        fenced=1
      fi
    fi
    if [[ -n "$(printf '%s' "$render" | yq -r 'select(.kind == "Ingress") | .metadata.name' | sed '/^$/d')" ]]; then
      red "  bridge: an Ingress is rendered, and a caller FerroBRIDGE admits acts on the CDR"
      fenced=1
    fi
    if [[ "$(printf '%s' "$render" | yq -r 'select(.kind == "Service" and .metadata.name == "ferroehr-bridge") | .spec.type // "ClusterIP"' | sed '/^$/d')" != "ClusterIP" ]]; then
      red "  bridge: the Service is not ClusterIP"
      fenced=1
    fi
    if [[ "$(printf '%s' "$render" | yq -r 'select(.kind == "NetworkPolicy" and .metadata.name == "ferroehr-terminology") | [.spec.ingress[0].from[].podSelector.matchLabels["app.kubernetes.io/name"]] | join(",")' | sed '/^$/d')" != "ferroehr,ferroehr-bridge" ]]; then
      red "  bridge: FerroTERM's policy does not admit FerroBRIDGE beside the CDR"
      fenced=1
    fi
  fi
  if render="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "${CI_DIR}/all-features-values.yaml" \
               -s templates/networkpolicy.yaml 2>&1)"; then
    if [[ "$(printf '%s' "$render" | yq -r 'select(.metadata.name == "ferroehr") | [.spec.ingress[0].from[].podSelector.matchLabels["app.kubernetes.io/name"] // ""] | join(",")' | sed '/^$/d')" != *"ferroehr-bridge"* ]]; then
      red "  bridge: the narrowed CDR policy does not admit FerroBRIDGE, which locks it out of the CDR"
      fenced=1
    fi
  else
    red "  bridge: the all-features CDR policy no longer renders:"
    printf '%s\n' "$render" | sed -n 1,4p
    fenced=1
  fi
  if [[ "$fenced" -eq 0 ]]; then
    echo "  bridge: ingress is exactly the named peers, egress is the CDR + FerroTERM + DNS, no Ingress, ClusterIP, and the CDR and FerroTERM policies admit it"
  else
    FAIL=1
  fi
}
network_policy_gate

# ── The HL7 v2 listener: its port, its Service and its peers go together ──────
# A sender reaches FerroBRIDGE only when the listener, the container port, the
# Service and the NetworkPolicy rule name one port, and each peer list must
# open its own port alone: a sender on the HTTP port would act on the CDR.
# <render> <jq program>: the program's answer over the array of its documents.
hl7v2_fact() {
  local render="$1" program="$2"
  yq ea -o=json '[.]' - <<<"$render" | jq -r "$program"
}

hl7v2_gate() {
  bold "── FerroBRIDGE's HL7 v2 listener ─────────────────────────"
  local overlay="${CI_DIR}/bridge-hl7v2-values.yaml" broken=0 tls plain off
  if ! tls="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$overlay" 2>&1)" \
     || ! plain="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$overlay" \
                     --set bridge.hl7v2.tls.existingSecret= --set bridge.hl7v2.service.type=ClusterIP 2>&1)" \
     || ! off="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$overlay" \
                   --set bridge.hl7v2.enabled=false 2>&1)"; then
    red "  the HL7 v2 overlay does not render, over TLS, plain and off"
    FAIL=1
    return
  fi
  local policy='.[] | select(.kind == "NetworkPolicy" and .metadata.name == "ferroehr-bridge") | [.spec.ingress[] | "\(.ports[0].port)=\(.from | tojson)"] | join(" ")'
  local service='.[] | select(.kind == "Service" and .metadata.name == "ferroehr-bridge-hl7v2") | "\(.spec.type // "ClusterIP") \(.spec.externalTrafficPolicy // "-") \(.spec.ports[0].port)>\(.spec.ports[0].targetPort)"'
  local port='.[] | select(.kind == "Deployment" and .metadata.name == "ferroehr-bridge") | [.spec.template.spec.containers[0].ports[] | "\(.name)=\(.containerPort)"] | join(" ")'
  local toml='.[] | select(.kind == "ConfigMap" and .metadata.name == "ferroehr-bridge") | .data["config.toml"]'
  local note='.[] | select(.kind == "Service" and .metadata.name == "ferroehr-bridge-hl7v2") | .metadata.annotations["kubernetes.io/description"]'
  # <label> <expected> <render> <program>
  hl7v2_expect() {
    local label="$1" expected="$2" actual
    actual="$(hl7v2_fact "$3" "$4")"
    [[ "$actual" == "$expected" ]] && return 0
    red "  ${label}: expected '${expected}', the render has '${actual}'"
    broken=1
  }
  hl7v2_expect "the two ingress rules" \
    '8080=[{"podSelector":{"matchLabels":{"ferrobridge.example/client":"true"}}}] 2575=[{"ipBlock":{"cidr":"192.0.2.10/32"}}]' "$tls" "$policy"
  hl7v2_expect "the Service" "LoadBalancer Local 2575>mllp" "$tls" "$service"
  hl7v2_expect "a ClusterIP Service" "ClusterIP - 2575>mllp" "$plain" "$service"
  hl7v2_expect "the container ports" "http=8080 mllp=2575" "$tls" "$port"
  hl7v2_expect "the container ports while off" "http=8080" "$off" "$port"
  hl7v2_expect "no Service while off" "" "$off" "$service"
  local tls_toml plain_toml
  tls_toml="$(hl7v2_fact "$tls" "$toml")"
  plain_toml="$(hl7v2_fact "$plain" "$toml")"
  if [[ "$tls_toml" != *'listen = "0.0.0.0:2575"'* || "$tls_toml" != *client_ca_file* || "$tls_toml" == *'[hl7v2.plain]'* ]]; then
    red "  with a TLS Secret the configuration does not name the TLS listener alone"
    broken=1
  fi
  if [[ "$plain_toml" != *'bind = "0.0.0.0:2575"'* || "$plain_toml" == *'[hl7v2.tls]'* ]]; then
    red "  without a TLS Secret the configuration does not name the plain listener alone"
    broken=1
  fi
  if [[ "$(hl7v2_fact "$plain" "$note")" != *"NOT ENCRYPTED"* || "$(hl7v2_fact "$tls" "$note")" == *"NOT ENCRYPTED"* ]]; then
    red "  the Service does not say whether its messages are encrypted"
    broken=1
  fi
  if [[ "$broken" -eq 0 ]]; then
    echo "  one port from the listener to the Service, each peer list opens its own port alone, TLS or a plain listener that says so, and nothing while off"
  else
    FAIL=1
  fi
}
hl7v2_gate

# ── Every `fail` in a template is a refusal, and every refusal is PROBED ──────
# A `fail` decides something for an operator, and it ships as a string nothing
# executes: the render that would trigger it is precisely the render nobody
# runs. The egress refusal shipped a whole release guarded by nothing, which is
# not a lapse in diligence — it is the DEFAULT outcome for a branch with no
# probe, so the class is closed structurally rather than case by case.
#
# The registry below is the chart's complete refusal set — one record per `fail`
# call under templates/ — and it is checked in BOTH directions:
#
#   * every record's probe is rendered and must be REFUSED, with the message
#     naming the values an operator has to change. A refusal that fires without
#     naming its remedy is a crash with prose attached, and the message text is
#     the entire user interface of a render-time refusal.
#   * every `fail` found by grepping templates/ must have a record. This is the
#     half that stops the class from regrowing: a refusal added without a probe
#     fails this script on the commit that adds it, not a release later.
#
# The reverse direction is checked too — a record whose `fail` no longer exists
# fails as well, because a probe that can never fire is a gate reporting a
# property nothing has.
#
# Every probe value is one no release can equal (release_shaped_probe above):
# secrets are SENTINEL_PROBE, hosts are under the reserved example.com, and the
# FerroTERM tag is not a version at all, so no future pin can make it accepted.
#
# <template>|<substring unique to that fail's message>|<values file>|<--set probe>|<what the refusal must name, `;`-separated>
refusal_registry_gate() {
  bold "── template refusals: every \`fail\` is probed ────────────"
  local base="${CI_DIR}/default-values.yaml"
  local basic="${CI_DIR}/basic-auth-values.yaml"
  local viewer="${CI_DIR}/viewer-values.yaml"
  local bridge="${CI_DIR}/bridge-values.yaml"
  local tls="${CI_DIR}/server-tls-values.yaml"
  local hl7v2="${CI_DIR}/bridge-hl7v2-values.yaml"
  local -a registry=(
    "deployment.yaml|no authentication mechanism is configured|${base}|--set config.auth.issuer=null|config.auth.basic.users;config.auth.issuer"
    "_helpers.tpl|these values do not name|${base}|--set database.existingSecret= --set database.party.existingSecret= --set database.verifyExistingSecret= --set migrations.job.existingSecret=|database.existingSecret (the login ferroehr_clinical);database.party.existingSecret;database.verifyExistingSecret;migrations.job.existingSecret;separate-logins.sql;database.singleCredential=true"
    "_helpers.tpl|these values name another login too|${base}|--set database.singleCredential=true|database.party.existingSecret;database.verifyExistingSecret;migrations.job.existingSecret"
    "_helpers.tpl|a login that can only read which ran|${base}|--set config.database.migrations=apply --set database.migrateExistingSecret=ferroehr-db-migrate|database.verifyExistingSecret;config.database.migrations;migration Job"
    "_helpers.tpl|name the same key of the same Secret|${base}|--set migrations.job.existingSecret=ferroehr-db|database.existingSecret;migrations.job.existingSecret"
    "deployment.yaml|server.tls.client_auth is|${tls}|--set config.server.tls.client_auth=required|config.server.tls.client_auth;optional"
    "ingress.yaml|ingress.backendTlsAnnotations is empty|${tls}|--set ingress.backendTlsAnnotations=null|ingress.backendTlsAnnotations;nginx.ingress.kubernetes.io/backend-protocol"
    "hpa.yaml|with every target utilisation at 0|${base}|--set autoscaling.enabled=true --set autoscaling.targetCPUUtilizationPercentage=0 --set autoscaling.targetMemoryUtilizationPercentage=0|autoscaling.targetCPUUtilizationPercentage;autoscaling.targetMemoryUtilizationPercentage"
    "_helpers.tpl|recovery.journalExistingClaim is empty|${base}|--set config.deployment.profile=production|withdrawals_not_kept;config.deployment.accepts;recovery.keyExistingSecret"
    "_helpers.tpl|config.deployment.profile is unset, and the chart has no default|${base}|--set config.deployment.profile=null|config.deployment.profile;sandbox;production;values-production.yaml"
    "_helpers.tpl|refusing to render a secret into the ConfigMap|${base}|--set-string config.database.url=SENTINEL_PROBE|config.database.url;database.existingSecret"
    "_helpers.tpl|has no matching entry at config.auth.basic.users[]|${basic}|--set-string secrets.basicUserPasswordHashes.ghost=SENTINEL_PROBE|secrets.basicUserPasswordHashes.ghost"
    "_helpers.tpl|declares no grant|${base}|--set-string secrets.terminologyClientSecret=SENTINEL_PROBE|secrets.terminologyClientSecret;config.terminology.endpoint.credentials.oauth"
    "_helpers.tpl|config.pixm.endpoint.credentials.oauth holds no grant|${base}|--set-string secrets.ehrIndexClientSecret=SENTINEL_PROBE --set config.pixm.endpoint.credentials.oauth=null|secrets.ehrIndexClientSecret;config.pixm.endpoint.credentials.oauth"
    "_helpers.tpl|already points the subject index at the in-cluster FerroPIX|${base}|--set config.record.subject_index=local|config.record.subject_index;ferropix.enabled=false"
    "_helpers.tpl|the configuration names no patient identity source|${base}|--set ferropix.enabled=false|config.pixm.endpoint.url;config.record.subject_index=local"
    "_helpers.tpl|already points config.terminology.endpoint.url|${base}|--set terminology.enabled=true --set config.terminology.endpoint.url=https://tx.example.com/fhir|config.terminology.endpoint.url;terminology.wireCdr"
    "_helpers.tpl|contradicts terminology.failOnError|${base}|--set terminology.enabled=true --set config.terminology.on_error=refuse|config.terminology.on_error;terminology.failOnError"
    "_helpers.tpl|while terminology.image.digest is non-empty|${base}|--set terminology.enabled=true --set terminology.image.tag=never-a-release|terminology.image.tag;terminology.image.digest"
    "_helpers.tpl|the chart injects both|${base}|--set config.usage_report.enabled=false|config.usage_report.enabled;usageReport.enabled"
    "_helpers.tpl|a dependency chart cannot read this chart's switch|${CI_DIR}/all-features-values.yaml|--set usageReport.enabled=false|ferropix.usageReport.enabled=false;ferropix.enabled=false"
    "_helpers.tpl|sets a key the chart already writes|${bridge}|--set bridge.image.digest= --set bridge.image.tag=branch-build --set bridge.config.usage_report.enabled=true|bridge.config.usage_report.enabled;bridge.usageReport.enabled"
    "_helpers.tpl|while bridge.image.digest is non-empty|${bridge}|--set bridge.image.tag=never-a-release|bridge.image.tag;bridge.image.digest"
    "_helpers.tpl|refusing to render a secret into FerroBRIDGE's ConfigMap|${bridge}|--set-string bridge.config.cdm.url=SENTINEL_PROBE|bridge.config.cdm.url;_file"
    "_helpers.tpl|refusing to render a secret into FerroBRIDGE's ConfigMap|${bridge}|--set terminology.enabled=false --set-string bridge.config.terminology.endpoint.credentials.bearer_token=SENTINEL_PROBE|bridge.config.terminology.endpoint.credentials.bearer_token;bridge.extraVolumes"
    "_helpers.tpl|sets a key the chart already writes|${bridge}|--set-string bridge.config.cdr.endpoint.url=http://cdr.example.com/v1|bridge.config.cdr.endpoint;bridge.cdr.oauth"
    "_helpers.tpl|sets a key the chart already writes|${bridge}|--set-string bridge.config.cdr.endpoint.credentials.user=probe|bridge.config.cdr.endpoint"
    "_helpers.tpl|sets a key the chart already writes|${bridge}|--set-string bridge.config.terminology.endpoint.url=http://tx.example.com/r4|bridge.config.terminology;terminology.enabled=false"
    "_helpers.tpl|sets a key the chart already writes|${bridge}|--set-string bridge.config.mappings.directory=/srv/mappings|bridge.config.mappings.directory;bridge.mappings.existingConfigMap"
    "_helpers.tpl|sets a key the chart already writes|${bridge}|--set-string bridge.config.server.listen=[::]:9090|bridge.config.server.listen"
    "_helpers.tpl|sets a key the chart already writes|${bridge}|--set-string bridge.config.state.url_file=/srv/state-url|bridge.config.state.url_file;bridge.state"
    "_helpers.tpl|refusing to render a secret into FerroBRIDGE's ConfigMap|${bridge}|--set-string bridge.config.state.url=SENTINEL_PROBE|bridge.config.state.url;_file"
    "_helpers.tpl|sets a key the chart already writes|${CI_DIR}/all-features-values.yaml|--set bridge.config.facade.enabled=true --set-string bridge.config.facade.custodian.name=Probe --set-string bridge.config.facade.custodian.identifier_system=urn:example:provider --set-string bridge.config.facade.custodian.identifier_value=probe --set-string bridge.config.identity_source.endpoint.url=http://pix.example.org/fhir|bridge.config.identity_source.endpoint.url;ferropix.enabled=false"
    "_helpers.tpl|needs FerroBRIDGE's state store and bridge.state names none|${bridge}|--set bridge.state.existingSecret= --set bridge.config.operator.enabled=true|bridge.config.operator.enabled;bridge.state.existingSecret;PostgreSQL 19"
    "_helpers.tpl|bridge.config.state is set while bridge.state names no DSN|${bridge}|--set bridge.state.existingSecret= --set bridge.config.state.max_connections=SENTINEL_PROBE|bridge.config.state;bridge.state.existingSecret"
    "_helpers.tpl|names your own keys and bridge.state.numbers.existingSecret names none|${bridge}|--set bridge.state.numbers.existingSecret=|bridge.state.numbers.existingSecret;openssl rand -base64 32"
    "_helpers.tpl|is a key FerroBRIDGE refuses to start on|${bridge}|--set-string bridge.config.facade.summary.packages[0]=/srv/packages|bridge.config.facade.summary.packages;bridge.config.facade.packages"
    "_helpers.tpl|needs [facade.custodian]|${bridge}|--set bridge.config.facade.enabled=true|bridge.config.facade.custodian.name;bridge.config.facade.custodian.identifier_system;bridge.config.facade.custodian.identifier_value"
    "_helpers.tpl|without an endpoint: set bridge.config.identity_source.endpoint.url|${bridge}|--set bridge.config.facade.enabled=true --set-string bridge.config.facade.custodian.name=Probe --set-string bridge.config.facade.custodian.identifier_system=urn:example:provider --set-string bridge.config.facade.custodian.identifier_value=probe|bridge.config.identity_source.endpoint.url;ferropix.enabled=true"
    "_helpers.tpl|keys every EHR by the patient's ITI-83 pseudonym|${bridge}|--set bridge.config.facade.enabled=true --set-string bridge.config.facade.custodian.name=Probe --set-string bridge.config.facade.custodian.identifier_system=urn:example:provider --set-string bridge.config.facade.custodian.identifier_value=probe --set-string bridge.config.identity_source.endpoint.url=http://pix.example.org/fhir|bridge.config.identity_source.pseudonym_domain;bridge.config.identity_source.source_domains"
    "bridge.yaml|with an empty bridge.networkPolicy.ingressFrom|${bridge}|--set bridge.networkPolicy.ingressFrom=null|bridge.networkPolicy.ingressFrom;auth.enabled"
    "bridge.yaml|with an empty bridge.hl7v2.ingressFrom|${hl7v2}|--set bridge.hl7v2.ingressFrom=null|bridge.hl7v2.ingressFrom;ipBlock"
    "_helpers.tpl|needs FerroBRIDGE's FHIR facade, which its messages are written through|${hl7v2}|--set bridge.config.facade.enabled=false --set terminology.enabled=false|bridge.config.facade.enabled=true;terminology.enabled=true;bridge.config.terminology"
    "_helpers.tpl|sets a key the chart already writes|${hl7v2}|--set-string bridge.config.hl7v2.plain.bind=0.0.0.0:2576|bridge.config.hl7v2.plain;bridge.hl7v2"
    "bridge.yaml|with an empty bridge.cdr.existingSecret|${bridge}|--set bridge.cdr.existingSecret=|bridge.cdr.existingSecret;client_secret"
    "_helpers.tpl|without bridge.cdr.oauth.issuer and bridge.cdr.oauth.clientId|${bridge}|--set bridge.cdr.oauth.clientId=|bridge.cdr.oauth.issuer;bridge.cdr.oauth.clientId;system/"
    "_helpers.tpl|is not an issuer of config.auth.issuer|${bridge}|--set bridge.cdr.oauth.issuer=https://untrusted.example.org|config.auth.issuer;audience"
    "bridge.yaml|with an empty bridge.mappings.files|${bridge}|--set bridge.mappings.files=null|bridge.mappings.files;..data"
    "bridge.yaml|with an empty bridge.mappings.existingConfigMap|${bridge}|--set bridge.mappings.existingConfigMap=|bridge.mappings.existingConfigMap"
    "_helpers.tpl|recovery.keyExistingSecret is empty|${base}|--set recovery.journalExistingClaim=journal --set config.recovery.keep_days=90|recovery.keyExistingSecret;openssl rand -base64 32"
    "_helpers.tpl|config.recovery.keep_days is not|${base}|--set recovery.journalExistingClaim=journal --set recovery.keyExistingSecret=sealed|config.recovery.keep_days"
    "_helpers.tpl|is mounted by more than one pod|${base}|--set recovery.journalExistingClaim=journal --set recovery.keyExistingSecret=sealed --set config.recovery.keep_days=90|recovery.journalShared=true;replicaCount=1;autoscaling.enabled=false;strategy.type=Recreate"
    "_helpers.tpl|service.tls.caExistingSecret is empty|${bridge}|--set config.server.tls.certificate_file=/tls.crt --set config.server.tls.key_file=/tls.key|FerroBRIDGE (bridge.enabled);service.tls.caExistingSecret;DNS SAN"
    "_helpers.tpl|service.tls.caExistingSecret is empty|${viewer}|--set config.server.tls.certificate_file=/tls.crt --set config.server.tls.key_file=/tls.key|the viewer (viewer.enabled);service.tls.caExistingSecret"
    "_helpers.tpl|service.tls.caExistingSecret is empty|${base}|--set config.server.tls.certificate_file=/tls.crt --set config.server.tls.key_file=/tls.key --set metrics.serviceMonitor.enabled=true|the ServiceMonitor scrape;service.tls.caExistingSecret"
    "_helpers.tpl|the chart injects both|${base}|--set-string config.usage_report.deployment=compose|config.usage_report.deployment;usageReport.enabled"
    "networkpolicy.yaml|networkPolicy.ingressAllowAll=false with an empty|${base}|--set networkPolicy.ingressAllowAll=false|networkPolicy.ingressFrom;hardening-network-policy.md"
    "networkpolicy.yaml|with no destination for the database|${base}|--set networkPolicy.egress.enabled=true|networkPolicy.egress.database.to;hardening-network-policy.md"
    "viewer.yaml|viewer.networkPolicy.ingressAllowAll=false with an empty|${viewer}|--set viewer.networkPolicy.ingressAllowAll=false|viewer.networkPolicy.ingressFrom;hardening-network-policy.md"
    "viewer.yaml|and viewer.url is empty|${viewer}|--set viewer.url=|viewer.url;APP_URL"
    "viewer.yaml|and viewer.appKey.existingSecret is empty|${viewer}|--set viewer.appKey.existingSecret=|viewer.appKey.existingSecret;APP_KEY"
    "viewer.yaml|the viewer would offer no way to sign in|${viewer}|--set viewer.signIn.basic=false|viewer.signIn.basic;viewer.auth.oidc.enabled"
    "_helpers.tpl|the viewer reaches ITS-REST at its product root|${viewer}|--set-string config.api.base_path=/SENTINEL_PROBE|config.api.base_path;/openehr/v1"
    "backup-cronjob.yaml|persistentVolumeClaim is empty|${base}|--set backup.enabled=true --set backup.party.persistentVolumeClaim=party-dumps|backup.clinical.persistentVolumeClaim"
    "backup-cronjob.yaml|persistentVolumeClaim is empty|${base}|--set backup.enabled=true --set backup.clinical.persistentVolumeClaim=clinical-dumps|backup.party.persistentVolumeClaim"
    "backup-cronjob.yaml|name the same claim|${base}|--set backup.enabled=true --set backup.clinical.persistentVolumeClaim=one-claim --set backup.party.persistentVolumeClaim=one-claim|backup.clinical.persistentVolumeClaim;backup.party.persistentVolumeClaim"
    "backup-cronjob.yaml|existingSecret is empty|${base}|--set backup.enabled=true --set backup.clinical.persistentVolumeClaim=clinical-dumps --set backup.party.persistentVolumeClaim=party-dumps|backup.clinical.existingSecret;silently partial"
    "backup-cronjob.yaml|existingSecret is empty|${base}|--set backup.enabled=true --set backup.clinical.persistentVolumeClaim=clinical-dumps --set backup.party.persistentVolumeClaim=party-dumps --set backup.clinical.existingSecret=clinical-backup-dsn|backup.party.existingSecret;its own role"
    # The audit domain joins the same three refusals, and only when
    # database.audit gives it a database of its own: without that set, the
    # probes above already pass with no audit claim and no audit secret,
    # which is what proves the third job is conditional rather than always on.
    "backup-cronjob.yaml|persistentVolumeClaim is empty|${base}|--set database.audit.existingSecret=audit-dsn --set backup.enabled=true --set backup.clinical.persistentVolumeClaim=clinical-dumps --set backup.party.persistentVolumeClaim=party-dumps|backup.audit.persistentVolumeClaim;nothing backs up the access log"
    "backup-cronjob.yaml|name the same claim|${base}|--set database.audit.existingSecret=audit-dsn --set backup.enabled=true --set backup.clinical.persistentVolumeClaim=clinical-dumps --set backup.party.persistentVolumeClaim=one-claim --set backup.audit.persistentVolumeClaim=one-claim|backup.party.persistentVolumeClaim;backup.audit.persistentVolumeClaim"
    "backup-cronjob.yaml|existingSecret is empty|${base}|--set database.audit.existingSecret=audit-dsn --set backup.enabled=true --set backup.clinical.persistentVolumeClaim=clinical-dumps --set backup.party.persistentVolumeClaim=party-dumps --set backup.audit.persistentVolumeClaim=audit-dumps --set backup.clinical.existingSecret=clinical-backup-dsn --set backup.party.existingSecret=party-backup-dsn|backup.audit.existingSecret;not where this trail lives"
  )

  local record values probe wants want out refused=0
  for record in "${registry[@]}"; do
    values="$(cut -d'|' -f3 <<<"$record")"
    probe="$(cut -d'|' -f4 <<<"$record")"
    wants="$(cut -d'|' -f5 <<<"$record")"
    release_shaped_probe "$probe" || refused=1
    # shellcheck disable=SC2086  # the probe is a deliberate multi-word --set list
    if out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values" $probe 2>&1)"; then
      red "  NOT REFUSED: ${probe} rendered instead of failing"
      refused=1
      continue
    fi
    while IFS= read -r want; do
      [[ -n "$want" ]] || continue
      grep -qF -- "$want" <<<"$out" && continue
      red "  ${probe} was refused, but the message does not name '${want}':"
      printf '%s\n' "$out" | sed -n 1,4p
      refused=1
    done < <(tr ';' '\n' <<<"$wants")
  done
  if [[ "$refused" -eq 0 ]]; then
    echo "  all ${#registry[@]} refusals fire, each naming the values that fix them"
  else
    FAIL=1
  fi

  # The enumeration. `fail` as a template FUNCTION is `fail "…"`, `fail (…)` or
  # `fail $…`; prose about failing ("fail to mount", "fail the render") is not
  # followed by one of those, which is what keeps the comment-heavy templates
  # out of this scan.
  local sites site file content anchor covered missing=0 orphaned=0 count=0
  sites="$(grep -rnE '(^|[^[:alnum:]_.])fail[[:space:]]*[("$]' "${CHART_DIR}/templates" || true)"
  while IFS= read -r site; do
    [[ -n "$site" ]] || continue
    count=$((count + 1))
    file="${site%%:*}"
    file="${file##*/}"
    content="${site#*:}"
    content="${content#*:}"
    covered=0
    for record in "${registry[@]}"; do
      [[ "$(cut -d'|' -f1 <<<"$record")" == "$file" ]] || continue
      anchor="$(cut -d'|' -f2 <<<"$record")"
      case "$content" in *"$anchor"*) covered=1 ;; *) ;; esac
    done
    if [[ "$covered" -eq 0 ]]; then
      red "  UNPROBED \`fail\`: ${site%%:*}:$(cut -d: -f2 <<<"$site")"
      red "  Add a record to refusal_registry_gate: the values that must be refused,"
      red "  and what the message has to name. A refusal nothing renders is a comment."
      missing=1
    fi
  done <<<"$sites"

  for record in "${registry[@]}"; do
    file="$(cut -d'|' -f1 <<<"$record")"
    anchor="$(cut -d'|' -f2 <<<"$record")"
    covered=0
    while IFS= read -r site; do
      [[ -n "$site" ]] || continue
      [[ "${site%%:*}" == *"/${file}" ]] || continue
      content="${site#*:}"
      content="${content#*:}"
      case "$content" in *"$anchor"*) covered=1 ;; *) ;; esac
    done <<<"$sites"
    if [[ "$covered" -eq 0 ]]; then
      red "  STALE probe: no \`fail\` in ${file} says '${anchor}' any more — drop or re-anchor the record"
      orphaned=1
    fi
  done

  if [[ "$missing" -eq 0 && "$orphaned" -eq 0 ]]; then
    echo "  ${count} \`fail\` call(s) in templates/, each with a probe; no probe without its \`fail\`"
  else
    FAIL=1
  fi
}
refusal_registry_gate

# ── The values schema must refuse and permit exactly what it claims to ────────
# A schema that is present but vacuous is worse than none: `helm template` stays
# green, Artifact Hub renders a Values-schema tab, and an operator reads both as
# evidence their values file was checked. So the file is exercised from both
# sides — every refusal it promises, and every place it must stay OPEN.
#
# It has to stay open in two directions. `config:` is a 1:1 passthrough of the
# SERVER's TOML tree, adjudicated at boot by the binary that owns that
# vocabulary; typing it here would fork the config tree into the chart and refuse
# keys the server accepts. And `global:` is what a parent chart injects when this
# chart is used as a dependency — refusing it would make the chart unusable as a
# subchart, with an error that names nothing the operator wrote.
schema_gate() {
  bold "── values schema ────────────────────────────────────────"
  local schema="${CHART_DIR}/values.schema.json"
  if [[ ! -f "$schema" ]]; then
    red "  missing: ${schema} — nothing validates an operator's values file, and"
    red "  Artifact Hub reports the chart as having no values schema."
    FAIL=1
    return
  fi
  # Not a preference: helm validates through a multi-draft library, but Artifact
  # Hub's renderer is typed against json-schema draft 4/6/7, so a newer dialect
  # renders wrong on the page that consumes the file.
  if ! grep -q 'json-schema.org/draft-07/schema' "$schema"; then
    red "  ${schema} does not declare the draft-07 dialect"
    FAIL=1
  fi

  # Each value is malformed by construction (a typo'd key, a wrong type, a
  # non-hex digest, an out-of-range port), never a version a release could ship.
  #
  # <helm --set argument>|<the refusal must name this>
  local -a refusals=(
    "autoscalng.enabled=true|additional properties 'autoscalng' not allowed"
    "probes.startup.periodSecond=5|/probes/startup"
    "replicaCount=two|/replicaCount"
    "image.pullPolicy=Sometimes|/image/pullPolicy"
    "image.digest=sha256:nothex|/image/digest"
    "service.port=70000|/service/port"
    "metrics.serviceMonitor.interval=30|/metrics/serviceMonitor/interval"
    "networkPolicy.ingressAllowAll=maybe|/networkPolicy/ingressAllowAll"
    "viewer.networkPolicy.ingressAllowAll=maybe|/viewer/networkPolicy/ingressAllowAll"
    "termnology.enabled=true|additional properties 'termnology' not allowed"
    "terminology.enabled=maybe|/terminology/enabled"
    "terminology.service.port=70000|/terminology/service/port"
    "terminology.image.pullPolicy=Sometimes|/terminology/image/pullPolicy"
    "terminology.image.digest=sha256:nothex|/terminology/image/digest"
    "terminology.logFormat=verbose|/terminology/logFormat"
    "terminology.index.mountPath=data/index|/terminology/index/mountPath"
    "bridge.enabled=maybe|/bridge/enabled"
    "bridge.ingress.enabled=true|additional properties 'ingress' not allowed"
    "bridge.service.type=NodePort|additional properties 'type' not allowed"
    "bridge.hl7v2.service.type=ExternalName|/bridge/hl7v2/service/type"
    "bridge.hl7v2.ingressFrom[0].podSelector=null|/bridge/hl7v2/ingressFrom/0"
    "bridge.hl7v2.tls.minVersion=ssl3|/bridge/hl7v2/tls/minVersion"
    "bridge.hl7v2.senders[0].facility=PROBE|additional properties 'senders' not allowed"
    "bridge.networkPolicy.ingressAllowAll=true|additional properties 'ingressAllowAll' not allowed"
    "bridge.cdr.auth=bearer|/bridge/cdr"
    "bridge.cdr.password=SENTINEL_PROBE|additional properties 'password' not allowed"
    "bridge.cdr.oauth.clientSecret=SENTINEL_PROBE|additional properties 'clientSecret' not allowed"
    "bridge.image.digest=sha256:nothex|/bridge/image/digest"
    "bridge.mappings.files[0]=..|/bridge/mappings/files/0"
    "backup.clinicl.schedule=@daily|additional properties 'clinicl' not allowed"
    "backup.enabled=maybe|/backup/enabled"
    "backup.clinical.schedule=17|/backup/clinical/schedule"
    "backup.party.schedule=daily|/backup/party/schedule"
    "backup.audit.schedule=nightly|/backup/audit/schedule"
    "backup.backoffLimit=-1|/backup/backoffLimit"
    "config.deployment.profile=true|/config/deployment/profile"
  )
  local refused=0 probe want out
  for case in "${refusals[@]}"; do
    probe="${case%%|*}"
    want="${case##*|}"
    release_shaped_probe "$probe" || refused=1
    if out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
              -f "${CI_DIR}/default-values.yaml" --set "$probe" 2>&1)"; then
      red "  NOT REFUSED: --set ${probe} rendered instead of failing schema validation"
      refused=1
    elif ! grep -qF -- "$want" <<<"$out"; then
      red "  --set ${probe} was refused, but the message does not mention '${want}':"
      printf '%s\n' "$out" | sed -n 1,4p
      refused=1
    fi
  done
  if [[ "$refused" -eq 0 ]]; then
    echo "  all ${#refusals[@]} malformed-values probes refused, each naming the offending path"
  else
    FAIL=1
  fi

  # The peer-shaped refusals, which `--set` cannot express: an empty map and an
  # empty selector are the values under test, and `--set x={}` sets a string.
  # They matter more than their spelling suggests — FerroTERM's policy has no
  # admit-everything key ON PURPOSE, and `namespaceSelector: {}` reaches that
  # state anyway ("if present but empty, it selects all namespaces",
  # https://kubernetes.io/docs/reference/kubernetes-api/policy-resources/network-policy-v1/,
  # NetworkPolicyPeer), so the schema is the only thing standing between an
  # operator adding a peer and a terminology endpoint open to the cluster.
  #
  # <helm --set-json argument>|<the refusal must name this>
  local -a json_refusals=(
    'terminology.networkPolicy.extraIngressFrom=[{"namespaceSelector":{}}]|/terminology/networkPolicy/extraIngressFrom/0/namespaceSelector'
    'terminology.networkPolicy.extraIngressFrom=[{"podSelector":{}}]|/terminology/networkPolicy/extraIngressFrom/0/podSelector'
    'terminology.networkPolicy.extraIngressFrom=[{"namespaceSelector":{"matchLabels":{}}}]|/terminology/networkPolicy/extraIngressFrom/0/namespaceSelector'
    'terminology.networkPolicy.extraIngressFrom=[{}]|/terminology/networkPolicy/extraIngressFrom/0'
  )
  local json_refused=0
  for case in "${json_refusals[@]}"; do
    probe="${case%%|*}"
    want="${case##*|}"
    if out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
              -f "${CI_DIR}/terminology-values.yaml" --set-json "$probe" 2>&1)"; then
      red "  NOT REFUSED: --set-json ${probe} rendered a peer that admits every source"
      json_refused=1
    elif ! grep -qF -- "$want" <<<"$out"; then
      red "  --set-json ${probe} was refused, but the message does not mention '${want}':"
      printf '%s\n' "$out" | sed -n 1,4p
      json_refused=1
    fi
  done
  # And the narrowing peer the book documents still renders, so the constraint
  # above is a narrowing of the wrong shapes rather than of the feature.
  if ! out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
              -f "${CI_DIR}/terminology-values.yaml" \
              --set-json 'terminology.networkPolicy.extraIngressFrom=[{"namespaceSelector":{"matchLabels":{"kubernetes.io/metadata.name":"ferrockm"}}}]' 2>&1)"; then
    red "  WRONGLY REFUSED: a peer naming a namespace must still render:"
    printf '%s\n' "$out" | sed -n 1,4p
    json_refused=1
  fi
  # FerroBRIDGE's ingressFrom carries the same peer constraint, and it is the
  # ONLY source list that policy has: there is no CDR peer beside it.
  local -a bridge_json_refusals=(
    'bridge.networkPolicy.ingressFrom=[{"namespaceSelector":{}}]|/bridge/networkPolicy/ingressFrom/0/namespaceSelector'
    'bridge.networkPolicy.ingressFrom=[{"podSelector":{}}]|/bridge/networkPolicy/ingressFrom/0/podSelector'
    'bridge.networkPolicy.ingressFrom=[{"podSelector":{"matchLabels":{}}}]|/bridge/networkPolicy/ingressFrom/0/podSelector'
    'bridge.networkPolicy.ingressFrom=[{}]|/bridge/networkPolicy/ingressFrom/0'
  )
  for case in "${bridge_json_refusals[@]}"; do
    probe="${case%%|*}"
    want="${case##*|}"
    if out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
              -f "${CI_DIR}/bridge-values.yaml" --set-json "$probe" 2>&1)"; then
      red "  NOT REFUSED: --set-json ${probe} rendered a peer that admits every source"
      json_refused=1
    elif ! grep -qF -- "$want" <<<"$out"; then
      red "  --set-json ${probe} was refused, but the message does not mention '${want}':"
      printf '%s\n' "$out" | sed -n 1,4p
      json_refused=1
    fi
  done
  if [[ "$json_refused" -eq 0 ]]; then
    echo "  all $(( ${#json_refusals[@]} + ${#bridge_json_refusals[@]} )) admit-everything peer shapes refused, and a peer that names a source still renders"
  else
    FAIL=1
  fi

  local -a acceptances=(
    "config.server.future_api_key=probe"
    "config.telemetry.otlp.endpoint=http://otel-collector:4317"
    "global.imageRegistry=registry.example.com"
    "config.deployment.profile=production,config.deployment.accepts={withdrawals_not_kept}"
  )
  local accepted=0
  for probe in "${acceptances[@]}"; do
    if ! out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
                -f "${CI_DIR}/default-values.yaml" --set "$probe" 2>&1)"; then
      red "  WRONGLY REFUSED: --set ${probe} must be accepted (see the note above this gate):"
      printf '%s\n' "$out" | sed -n 1,4p
      accepted=1
    fi
  done
  if [[ "$accepted" -eq 0 ]]; then
    echo "  all ${#acceptances[@]} must-stay-open probes accepted (server config vocabulary, parent-chart global)"
  else
    FAIL=1
  fi
}
schema_gate

# ── The live-test fixture must still track the chart ──────────────────────────
# WHY a `.claude/` path appears in a deploy gate: `.claude/skills/k8s-test/` holds
# the values overlay every cluster run installs with, so it is a consumer of this
# chart exactly like the overlays in ci/ — and the only thing that ever exercised
# it was a human running the skill, which happens when they are testing something
# ELSE. That is how it broke: the secret-routing change made `password_hash` under
# `config:` a refusal, the fixture still set it there, and nothing failed until the
# next live run would have. Same shape as the golden gate that ran in no workflow.
#
# This RENDERS, it does not deep-verify. The property is "the fixture still tracks
# the chart", not "the fixture is correct" — a live run checks the second.
fixture_gate() {
  bold "── live-test fixture ────────────────────────────────────"
  local repo_root fixture
  repo_root="$(cd "${SCRIPT_DIR}/../.." && pwd)"
  fixture="${repo_root}/.claude/skills/k8s-test/test-values.yaml"
  if [[ ! -f "$fixture" ]]; then
    red "  missing: .claude/skills/k8s-test/test-values.yaml — the k8s-test skill installs with it"
    FAIL=1
    return
  fi
  local rendered out
  rendered="$(mktemp)"
  if ! out="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$fixture" 2>&1)"; then
    red "  the k8s-test fixture NO LONGER RENDERS against this chart."
    red "  This is the FIXTURE being stale, not your chart change being wrong:"
    red "  .claude/skills/k8s-test/test-values.yaml needs the same edit your values change implies."
    printf '%s
' "$out" | sed -n 1,6p
    FAIL=1
    rm -f "$rendered"
    return
  fi
  printf '%s' "$out" > "$rendered"
  # The objects a live run actually drives; a fixture that renders but produces no
  # Deployment would pass a bare render check and fail the run.
  local missing=0 kind
  for kind in Deployment Service ServiceAccount NetworkPolicy; do
    grep -qE "^kind: ${kind}$" "$rendered" || { red "  fixture renders no ${kind}"; missing=1; }
  done
  # The live run authenticates, so the fixture must still configure a usable
  # mechanism — and the hash must arrive by the mounted route, not in the ConfigMap.
  grep -q 'password_hash_file' "$rendered" || { red "  fixture configures no Basic user via the mounted route (password_hash_file absent)"; missing=1; }
  # yq document selection, not a fixed grep window: the ConfigMap grows with
  # the config tree, and a `grep -A<n>` ceiling silently stops covering the
  # tail the day the document passes n lines (#2391).
  if grep -q 'argon2id' <<<"$(yq eval 'select(.kind == "ConfigMap")' "$rendered")"; then
    red "  fixture puts an Argon2id hash in the ConfigMap"
    missing=1
  fi
  if [[ "$missing" -eq 0 ]]; then
    echo "  the k8s-test fixture still renders a Deployment/Service/SA/NetworkPolicy with a mounted hash"
  else
    FAIL=1
  fi
  rm -f "$rendered"
}
fixture_gate

# ── The declared posture and the audit horizon reach ferroehr.toml ────────────
# A golden records whatever the render produced; this asserts what it must
# produce. The default render declares its deployment profile explicitly, and
# the audit-categories overlay renders the calendar-year horizon and no category
# map, which is the audit category admin register and no configuration key
# (#5442). The values are read from the ConfigMap's ferroehr.toml, the file the
# server actually loads.
rendered_toml() {
  local values="$1"
  helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values" \
    --show-only templates/configmap.yaml | yq '.data."ferroehr.toml"'
}
config_keys_gate() {
  bold "── declared posture + audit policy outside the chart ────"
  local toml missing=0
  toml="$(rendered_toml "${CI_DIR}/default-values.yaml")"
  grep -qE '^ *profile = "sandbox"$' <<<"$toml" \
    || { red "  the default render does not declare [deployment] profile = \"sandbox\""; missing=1; }
  toml="$(rendered_toml "${CI_DIR}/audit-categories-values.yaml")"
  if grep -qE '^ *\[(audit\.categories|privacy\.access_delay)' <<<"$toml"; then
    red "  audit-categories render carries a table the admin registers replace"
    missing=1
  fi
  if grep -qE '^ *(retention|sgb_v_309_controller) = ' <<<"$toml"; then
    red "  audit-categories render carries a retention key the access policy replaces"
    missing=1
  fi
  if [[ "$missing" -eq 0 ]]; then
    echo "  the default render declares sandbox; the audit overlay renders no register table and no retention key"
  else
    FAIL=1
  fi
}
config_keys_gate

# ── An overlay key the configuration does not define is refused ──────────────
# The per-overlay config-keys gate (gates/config-keys.sh) runs on every case
# below; this proves it can fail. The fixture sets the `[audit.syslog]
# transport` key #3897 removed, which chart-boot alone used to catch (#3901).
unknown_config_key_gate() {
  bold "── an unknown configuration key is refused ──────────────"
  local rendered out
  rendered="$(mktemp)"
  helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
    -f "${CI_DIR}/default-values.yaml" -f "${CI_DIR}/unknown-config-key-values.yaml" > "$rendered"
  if out="$(bash "$(dirname "$0")/gates/config-keys.sh" "$rendered" "$RELEASE_NAME")"; then
    red "  NOT REFUSED: audit.syslog.transport passed the config-keys gate"
    FAIL=1
  elif ! grep -qx 'audit.syslog.transport is not a key of ferroehr.default.toml' <<<"$out"; then
    red "  the gate failed, but did not name audit.syslog.transport:"
    printf '%s\n' "$out" | sed 's/^/    /'
    FAIL=1
  else
    echo "  audit.syslog.transport refused by name"
  fi
  # The [auth] shape of ferrohealth-smart 0.8, its issuer settings at the
  # section level, which 0.9 moved onto each [[auth.issuer]] table (#5003).
  helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
    -f "${CI_DIR}/default-values.yaml" --set 'config.auth.audience={ferroehr}' > "$rendered"
  if out="$(bash "$(dirname "$0")/gates/config-keys.sh" "$rendered" "$RELEASE_NAME")"; then
    red "  NOT REFUSED: the section-level auth.audience passed the config-keys gate"
    FAIL=1
  elif ! grep -qx 'auth.audience is not a key of ferroehr.default.toml' <<<"$out"; then
    red "  the gate failed, but did not name auth.audience:"
    printf '%s\n' "$out" | sed 's/^/    /'
    FAIL=1
  else
    echo "  the section-level auth.audience of the old [auth] shape refused by name"
  fi
  rm -f "$rendered"
}
unknown_config_key_gate

# ── The production overlay makes the separations it claims (#3678) ────────────
# values-production.yaml says which gap of [deployment] profile = "production" it
# closes and which one it accepts by name. A golden records the render; this
# asserts the claim, key by key, so an edit that reopens a gap fails here rather
# than at the operator's first boot. Whether the server ACCEPTS the posture is
# boot-check.sh's question, which evaluates it with the image itself.
toml_value() { # <toml> <section> <key>: the raw right-hand side, or nothing
  local toml="$1" section="$2" key="$3"
  awk -v want="$section" -v key="$key" '
    { line = $0; sub(/^[[:space:]]+/, "", line) }
    line ~ /^\[/ { section = line; gsub(/^\[|\]$/, "", section); next }
    section == want && index(line, key " = ") == 1 { print substr(line, length(key) + 4); exit }
  ' <<<"$toml"
}
production_overlay_gate() {
  bold "── production overlay: the separations it claims ────────"
  local values="${CHART_DIR}/values-production.yaml,${CI_DIR}/production-values.yaml" toml rendered missing=0
  local section key want got
  toml="$(rendered_toml "$values")"
  rendered="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values")"
  # <section>|<key>|<expected right-hand side>; an empty section is the root.
  while IFS='|' read -r section key want; do
    got="$(toml_value "$toml" "$section" "$key")"
    [[ "$got" == "$want" ]] \
      || { red "  [${section}] ${key} renders '${got}', the overlay claims ${want:-the key absent}"; missing=1; }
  done <<'CLAIMS'
deployment|profile|"production"
deployment|accepts|["plaintext_listener", "merges_not_followed", "withdrawals_not_kept"]
database|migrations|"verify"
audit|enabled|true
authz.rbac|ehr_access_default|"restricted"
authz.rbac|enabled|true
auth|enabled|true
server.tls|certificate_file|
management|listen|
CLAIMS
  grep -qE '^ *subject_namespaces = \[".+"' <<<"$toml" \
    || { red "  privacy.subject_namespaces is empty: open_subject_namespace would refuse the boot"; missing=1; }
  local file
  for file in DATABASE__URL_FILE DATABASE__PARTY__URL_FILE DATABASE__AUDIT__URL_FILE \
    DATABASE__MIGRATE_URL_FILE DATABASE__PARTY__MIGRATE_URL_FILE DATABASE__AUDIT__MIGRATE_URL_FILE; do
    [[ "$(yq -r "select(.kind == \"Deployment\" and .metadata.name == \"${RELEASE_NAME}\") | .spec.template.spec.containers[0].env[] | select(.name == \"FERROEHR__${file}\") | .name" <<<"$rendered")" == "FERROEHR__${file}" ]] \
      || { red "  the Deployment does not carry FERROEHR__${file}: a domain or the migrator shares a credential"; missing=1; }
  done
  [[ "$(yq -r 'select(.kind == "Job") | .metadata.name' <<<"$rendered")" == "${RELEASE_NAME}-migrate" ]] \
    || { red "  no migration Job renders: under migrate = verify nothing would prepare the schema"; missing=1; }
  local kind
  for kind in Deployment Job; do
    [[ "$(yq -r "select(.kind == \"${kind}\") | .spec.template.spec.containers[0].volumeMounts[] | select(.name == \"db-ca\") | .mountPath" <<<"$rendered")" == "/etc/ferroehr-db-ca" ]] \
      || { red "  the ${kind} does not mount the database CA at /etc/ferroehr-db-ca: a verify-full DSN's sslrootcert would name a missing file"; missing=1; }
  done
  [[ "$(yq -r "select(.kind == \"NetworkPolicy\" and .metadata.name == \"${RELEASE_NAME}\") | .spec.ingress[0].from | length" <<<"$rendered")" -gt 0 ]] \
    || { red "  the NetworkPolicy admits every source: the plaintext_listener acceptance rests on it admitting the ingress controller alone"; missing=1; }
  [[ "$(yq -r 'select(.kind == "Ingress") | .spec.tls | length' <<<"$rendered")" -gt 0 ]] \
    || { red "  the Ingress carries no tls block: the plaintext_listener acceptance rests on TLS ending there"; missing=1; }
  if [[ "$missing" -eq 0 ]]; then
    echo "  production, every evaluated separation made but the merges of the patient index, plaintext_listener accepted behind a TLS Ingress and a narrowed NetworkPolicy"
  else
    FAIL=1
  fi
}
production_overlay_gate

# ── One switch stops every family product's usage report ─────────────────────
# usageReport.enabled=false reaches FerroTERM (FERROTERM__USAGE_REPORT__ENABLED)
# and a FerroBRIDGE release that reads [usage_report]; each product's own
# usageReport.enabled still decides for it alone. The FerroPIX dependency chart
# reads only ferropix.usageReport.enabled, so the pair that would leave it on is
# a probed refusal (refusal_registry_gate) and the pair that stops it renders
# enabled = false in its ferropix.toml. No openEHR spec governs this: our own
# design.
usage_report_render() { # <values> <helm args...>: the whole render
  local values="$1"
  shift
  helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values" "$@"
}
usage_report_facts() { # <render file>: "ferroehr ferroterm ferrobridge" switches
  local file="$1" ehr term bridge
  ehr="$(yq 'select(.kind == "ConfigMap" and .metadata.name == "ferroehr") | .data."ferroehr.toml"' "$file")"
  term="$(yq 'select(.kind == "Deployment") | .spec.template.spec.containers[].env[]? | select(.name == "FERROTERM__USAGE_REPORT__ENABLED") | .value' "$file")"
  bridge="$(yq 'select(.kind == "ConfigMap") | .data."config.toml" // ""' "$file")"
  printf '%s %s %s\n' "$(toml_value "$ehr" usage_report enabled)" "${term:-none}" \
    "$(toml_value "$bridge" usage_report enabled | grep . || echo none)"
}
usage_report_gate() {
  bold "── one switch stops every family product's usage report ─"
  local bridge="${CI_DIR}/bridge-values.yaml" current=(--set bridge.image.digest= --set bridge.image.tag=branch-build)
  local rendered got want label failed=0
  rendered="$(mktemp)"
  while IFS='|' read -r label want args; do
    # shellcheck disable=SC2086  # the case's --set list is deliberately multi-word
    usage_report_render "$bridge" "${current[@]}" $args > "$rendered"
    got="$(usage_report_facts "$rendered")"
    if [[ "$got" != "$want" ]]; then
      red "  ${label}: FerroEHR, FerroTERM, FerroBRIDGE render '${got}', want '${want}'"
      failed=1
    fi
  done <<'CASES'
defaults report|true true true|
the one switch off|false false false|--set usageReport.enabled=false
each own value wins|false true true|--set usageReport.enabled=false --set terminology.usageReport.enabled=true --set bridge.usageReport.enabled=true
an own value off|true false false|--set terminology.usageReport.enabled=false --set bridge.usageReport.enabled=false
CASES
  usage_report_render "$bridge" --set usageReport.enabled=false > "$rendered"
  got="$(usage_report_facts "$rendered")"
  [[ "$got" == "false false false" ]] \
    || { red "  the pinned FerroBRIDGE renders '${got}', want 'false false false'"; failed=1; }
  usage_report_render "$bridge" --set usageReport.enabled=false \
    --set bridge.image.digest= --set bridge.image.tag=0.0.5 > "$rendered"
  got="$(usage_report_facts "$rendered")"
  [[ "$got" == "false false none" ]] \
    || { red "  a FerroBRIDGE before 0.0.7 (no [usage_report]) renders '${got}', want 'false false none'"; failed=1; }
  usage_report_render "${CI_DIR}/all-features-values.yaml" --set usageReport.enabled=false \
    --set ferropix.usageReport.enabled=false --show-only charts/ferropix/templates/configmap.yaml > "$rendered"
  got="$(toml_value "$(yq '.data."ferropix.toml"' "$rendered")" usage_report enabled)"
  [[ "$got" == "false" ]] || { red "  FerroPIX renders usage_report.enabled '${got}', want false"; failed=1; }
  rm -f "$rendered"
  if [[ "$failed" -eq 0 ]]; then
    echo "  usageReport.enabled=false stops FerroEHR, FerroTERM, FerroBRIDGE and (with its own key) FerroPIX; own values win"
  else
    FAIL=1
  fi
}
usage_report_gate

# ── The generated state-store keys: present, kept, mounted, never compared ────
# Every golden names bridge.state.seal.existingSecret and
# bridge.state.numbers.existingSecret, so no golden holds a generated key. This
# render takes the other path: neither Secret named, so the chart generates
# both (`lookup` finds nothing under `helm template`). The
# check asserts each Secret, its keep annotation, its mount and the `_file`
# keys that read it, and that each value is the base64 of 32 bytes; the
# values themselves are masked and never printed or compared.
bridge_seal_generation_gate() {
  bold "── generated state-store keys: kept, mounted, read by _file ─"
  local rendered secret deploy config key value failed=0
  rendered="$(mktemp)"
  helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "${CI_DIR}/bridge-values.yaml" \
    --set bridge.state.seal.existingSecret= --set bridge.state.numbers.existingSecret= > "$rendered"
  secret="$(yq 'select(.kind == "Secret" and .metadata.name == "ferroehr-bridge-state-numbers")' "$rendered")"
  [[ "$(yq '.metadata.annotations."helm.sh/resource-policy"' <<<"$secret")" == "keep" ]] \
    || { red "  no kept ferroehr-bridge-state-numbers Secret rendered"; failed=1; }
  value="$(yq '.data.numbers_key_chart_1 // ""' <<<"$secret" | base64 -d 2>/dev/null | base64 -d 2>/dev/null | wc -c | tr -d ' ')"
  [[ "$value" == "32" ]] || { red "  the generated numbers key is not the base64 of 32 bytes"; failed=1; }
  secret="$(yq 'select(.kind == "Secret" and .metadata.name == "ferroehr-bridge-state-seal")' "$rendered")"
  [[ -n "$secret" ]] || { red "  no ferroehr-bridge-state-seal Secret rendered"; failed=1; }
  [[ "$(yq '.metadata.annotations."helm.sh/resource-policy"' <<<"$secret")" == "keep" ]] \
    || { red "  the generated seal Secret carries no helm.sh/resource-policy: keep"; failed=1; }
  for key in lookup_key seal_key_chart_1; do
    value="$(yq ".data.${key} // \"\"" <<<"$secret" | base64 -d 2>/dev/null | base64 -d 2>/dev/null | wc -c | tr -d ' ')"
    [[ "$value" == "32" ]] || { red "  the generated seal Secret's ${key} is not the base64 of 32 bytes"; failed=1; }
  done
  deploy="$(yq 'select(.kind == "Deployment" and .metadata.name == "ferroehr-bridge")' "$rendered")"
  [[ "$(yq '.spec.template.spec.volumes[] | select(.name == "state-seal") | .secret.secretName' <<<"$deploy")" == "ferroehr-bridge-state-seal" ]] \
    || { red "  the state-seal volume does not mount the generated Secret"; failed=1; }
  [[ "$(yq '.spec.template.spec.containers[0].volumeMounts[] | select(.name == "state-seal") | .mountPath' <<<"$deploy")" == "/etc/ferrobridge/secrets/state-seal" ]] \
    || { red "  the state-seal volume is not mounted at /etc/ferrobridge/secrets/state-seal"; failed=1; }
  [[ "$(yq '.spec.template.spec.volumes[] | select(.name == "state-numbers") | .secret.secretName' <<<"$deploy")" == "ferroehr-bridge-state-numbers" ]] \
    || { red "  the state-numbers volume does not mount the generated Secret"; failed=1; }
  [[ "$(yq '.spec.template.spec.containers[0].volumeMounts[] | select(.name == "state-numbers") | .mountPath' <<<"$deploy")" == "/etc/ferrobridge/secrets/state-numbers" ]] \
    || { red "  the state-numbers volume is not mounted at /etc/ferrobridge/secrets/state-numbers"; failed=1; }
  config="$(yq 'select(.kind == "ConfigMap" and .metadata.name == "ferroehr-bridge") | .data."config.toml"' "$rendered")"
  grep -qF 'key_file = "/etc/ferrobridge/secrets/state-numbers/numbers_key_chart_1"' <<<"$config" \
    || { red "  config.toml does not read the numbers key through key_file"; failed=1; }
  grep -qF 'lookup_key_file = "/etc/ferrobridge/secrets/state-seal/lookup_key"' <<<"$config" \
    || { red "  config.toml does not read the lookup key through lookup_key_file"; failed=1; }
  grep -qF 'key_file = "/etc/ferrobridge/secrets/state-seal/seal_key_chart_1"' <<<"$config" \
    || { red "  config.toml does not read the seal key through key_file"; failed=1; }
  if grep -qE '^[[:space:]]*(lookup_key|key)[[:space:]]*=' <<<"$config"; then
    red "  config.toml carries a key value inline"; failed=1
  fi
  rm -f "$rendered"
  if [[ "$failed" -eq 0 ]]; then
    echo "  the generated seal and numbers Secrets are kept, mounted and read through _file, each key 32 bytes (values masked)"
  else
    FAIL=1
  fi
}
bridge_seal_generation_gate

# ── The migration Job: its account, and every database it must prepare ───────
# Two claims a golden cannot state. (1) The hook ServiceAccount survives a
# failed or slow hook: Helm deletes the `hook-succeeded` hooks that ran before a
# hook that fails (https://helm.sh/docs/topics/charts_hooks/), so the account
# carries `before-hook-creation` alone, and with serviceAccount.create=false the
# Job runs under the operator's named account and no hook account renders.
# (2) Under the production overlay every relocated domain's migrator reaches the
# Job, which is what prepares that cluster. (3) A migration that gave up on a
# lock (exit 75) fails the Job at once, under a deadline longer than its wait.
migration_job_gate() {
  bold "── migration Job: its account and the databases it prepares ─"
  local values="${CHART_DIR}/values-production.yaml,${CI_DIR}/production-values.yaml" rendered missing=0 domain
  rendered="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values")"
  [[ "$(yq -r "select(.kind == \"ServiceAccount\" and .metadata.name == \"${RELEASE_NAME}-migrate\") | .metadata.annotations[\"helm.sh/hook-delete-policy\"]" <<<"$rendered")" == "before-hook-creation" ]] \
    || { red "  the hook ServiceAccount's delete policy is not before-hook-creation alone: a failed hook would delete it under a running Job"; missing=1; }
  [[ "$(yq -r 'select(.kind == "Job") | .spec.template.spec.serviceAccountName' <<<"$rendered")" == "${RELEASE_NAME}-migrate" ]] \
    || { red "  with serviceAccount.create the Job does not run under the hook account"; missing=1; }
  for domain in PARTY AUDIT; do
    [[ "$(yq -r "select(.kind == \"Job\") | .spec.template.spec.containers[0].env[] | select(.name == \"FERROEHR__DATABASE__${domain}__MIGRATE_URL_FILE\") | .name" <<<"$rendered")" == "FERROEHR__DATABASE__${domain}__MIGRATE_URL_FILE" ]] \
      || { red "  the Job lacks FERROEHR__DATABASE__${domain}__MIGRATE_URL_FILE: it cannot prepare that domain's cluster"; missing=1; }
  done
  # The server verifies on logins that only read which migrations ran, so no
  # Secret of the Job, whose logins change the schema, reaches the pod.
  local shared
  shared="$(comm -12 \
    <(yq -r 'select(.kind == "Job") | .spec.template.spec.volumes[] | .projected.sources[].secret.name | select(. != null)' <<<"$rendered" | sort -u) \
    <(yq -r 'select(.kind == "Deployment" and .metadata.name == "'"$RELEASE_NAME"'") | .spec.template.spec.volumes[] | .projected.sources[].secret.name | select(. != null)' <<<"$rendered" | sort -u))"
  [[ -z "$shared" ]] \
    || { red "  the serving pod mounts a migrator's Secret: ${shared}"; missing=1; }
  [[ "$(yq -r 'select(.kind == "Job") | .spec.template.spec.volumes[] | select(.name == "migrator-secret") | .projected.sources | length' <<<"$rendered")" -eq 3 ]] \
    || { red "  the Job's migrator volume does not project three Secrets (the shared migrator and two domain migrators)"; missing=1; }
  [[ "$(yq -o=json -I=0 'select(.kind == "Job") | .spec.podFailurePolicy.rules[] | select(.action == "FailJob") | .onExitCodes' <<<"$rendered")" == '{"containerName":"migrate","operator":"In","values":[75]}' ]] \
    || { red "  exit 75 does not fail the Job: a second pod waits as long for the same lock and is cut off without a reason"; missing=1; }
  [[ "$(yq -r 'select(.kind == "Job") | .spec.activeDeadlineSeconds' <<<"$rendered")" -gt 330 ]] \
    || { red "  activeDeadlineSeconds ends the Job before a blocked migration can say why"; missing=1; }
  # With every domain in one database the Job needs one login, and gets no other.
  [[ "$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "${CI_DIR}/default-values.yaml" \
    | yq -o=json -I=0 'select(.kind == "Job")' \
    | jq -r '[.. | objects | (.secret, .secretRef, .secretKeyRef) // empty | .name // .secretName] | join(" ")')" == ferroehr-db-migrate ]] \
    || { red "  on one database the Job holds another Secret than the migrator's"; missing=1; }
  rendered="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values" \
    --set serviceAccount.create=false --set serviceAccount.name=operator-account)"
  # The FerroPIX dependency's account is that chart's own (ferropix.serviceAccount).
  [[ -z "$(yq -r 'select(.kind == "ServiceAccount" and ((.metadata.labels["helm.sh/chart"] // "") | test("^ferropix-") | not)) | .metadata.name' <<<"$rendered")" ]] \
    || { red "  serviceAccount.create=false still renders a ServiceAccount"; missing=1; }
  [[ "$(yq -r 'select(.kind == "Job") | .spec.template.spec.serviceAccountName' <<<"$rendered")" == "operator-account" ]] \
    || { red "  with serviceAccount.create=false the Job does not run under serviceAccount.name"; missing=1; }
  if [[ "$missing" -eq 0 ]]; then
    echo "  the hook account survives a failed hook, an operator account is used when named, the Job holds all four migrators, and exit 75 fails it at once"
  else
    FAIL=1
  fi
}
migration_job_gate

# ── The server's own TLS: every in-chart client follows the listener ─────────
# With config.server.tls set the CDR listener speaks TLS, so each client the
# chart wires to it (the viewer, FerroBRIDGE, the ServiceMonitor scrape, the
# kubelet's probes) must speak it too, and the first three must trust the CA
# named by service.tls.caExistingSecret. Judged on the TLS overlay AND on the
# same clients with TLS off, so a scheme hard-wired to either value fails one
# half. Each fact is read from the parsed object (gates/tls-clients.jq).
tls_client_facts() { # <rendered>: one "<fact> <value>" line per client fact
  local rendered="$1"
  yq -o=json -I0 '.' "$rendered" | jq -s -r --arg release "$RELEASE_NAME" -f "$(dirname "$0")/gates/tls-clients.jq"
}
server_tls_gate() {
  bold "── server TLS: the in-chart clients follow the listener ─"
  local on off unchecked facts missing=0 want got
  on="$(mktemp)"; off="$(mktemp)"; unchecked="$(mktemp)"
  helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "${CI_DIR}/server-tls-values.yaml" > "$on"
  helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "${CI_DIR}/server-tls-values.yaml" \
    --set config.server.tls=null > "$off"
  facts="$(tls_client_facts "$on")"
  # <fact>|<expected value>, one line per object the fact is read from.
  while IFS='|' read -r want got; do
    [[ -n "$want" ]] || continue
    grep -qxF "${want} ${got}" <<<"$facts" \
      || { red "  TLS on: ${want} is not '${got}'"; missing=1; }
  done <<CLAIMS
viewer-url|https://${RELEASE_NAME}:8080/ferroehr/rest/
viewer-management-url|https://${RELEASE_NAME}:8080/management/
bridge-url|https://${RELEASE_NAME}:8080/ferroehr/rest/openehr/v1
viewer-trust-roots|/etc/ferroehr-cdr-ca/ca.crt
bridge-certdir|/etc/ssl/certs:/etc/ferroehr-cdr-ca
viewer-ca-secret|ferroehr-server-ca
bridge-ca-secret|ferroehr-server-ca
viewer-ca-mount|/etc/ferroehr-cdr-ca
bridge-ca-mount|/etc/ferroehr-cdr-ca
service-appprotocol|https
scrape-scheme|https
scrape-ca-secret|ferroehr-server-ca
annotation-scheme|https
ingress-backend-protocol|HTTPS
CLAIMS
  [[ "$(grep -c -xF "probe-scheme HTTPS" <<<"$facts")" -eq 3 ]] \
    || { red "  TLS on: the server's three probes do not all use scheme HTTPS"; missing=1; }
  ! grep -qE '^(viewer|viewer-management|bridge)-url http://' <<<"$facts" \
    || { red "  TLS on: a client still calls the CDR over http://"; missing=1; }
  ! grep -q '^viewer-trust-roots-unchecked ' <<<"$facts" \
    || { red "  TLS on: caRevocation=required names the CA in trust_roots_without_revocation_file"; missing=1; }
  # service.tls.caRevocation=none moves the viewer's CA to the key with no
  # revocation check, for a CA that publishes none (a cert-manager CA issuer).
  helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "${CI_DIR}/server-tls-values.yaml" \
    --set service.tls.caRevocation=none > "$unchecked"
  facts="$(tls_client_facts "$unchecked")"
  if ! grep -qxF "viewer-trust-roots-unchecked /etc/ferroehr-cdr-ca/ca.crt" <<<"$facts" \
     || grep -q '^viewer-trust-roots ' <<<"$facts"; then
    red "  TLS on, caRevocation=none: the viewer's CA is not in trust_roots_without_revocation_file alone"
    missing=1
  fi
  facts="$(tls_client_facts "$off")"
  while IFS='|' read -r want got; do
    [[ -n "$want" ]] || continue
    grep -qxF "${want} ${got}" <<<"$facts" \
      || { red "  TLS off: ${want} is not '${got}'"; missing=1; }
  done <<CLAIMS
viewer-url|http://${RELEASE_NAME}:8080/ferroehr/rest/
viewer-management-url|http://${RELEASE_NAME}:8080/management/
bridge-url|http://${RELEASE_NAME}:8080/ferroehr/rest/openehr/v1
service-appprotocol|http
scrape-scheme|http
annotation-scheme|http
ingress-backend-protocol|absent
CLAIMS
  [[ "$(grep -c -xF "probe-scheme HTTP" <<<"$facts")" -eq 3 ]] \
    || { red "  TLS off: the server's three probes do not all use scheme HTTP"; missing=1; }
  ! grep -qE '^(viewer|bridge)-(certdir|trust-roots|trust-roots-unchecked|ca-secret|ca-mount) ' <<<"$facts" \
    || { red "  TLS off: a client still mounts or names the CDR CA"; missing=1; }
  rm -f "$on" "$off" "$unchecked"
  if [[ "$missing" -eq 0 ]]; then
    echo "  TLS on: viewer, FerroBRIDGE and the scrape call https and trust the named CA; the probes use HTTPS. TLS off: all http, no CA"
  else
    FAIL=1
  fi
}
server_tls_gate

# ── The viewer reaches the CDR and its management surface ────────────────────
# The viewer reaches the CDR at its product root, the REST base path less its
# `openehr/v1`, and the management surface where the CDR serves it: on the API
# port, or on its own when config.management.listen gives it one, which egress
# then admits beside the API port. All three are read from the render, for the
# default, a moved API base path, a moved management path and an own port.
viewer_cdr_gate() {
  bold "── viewer: the CDR, its management surface and egress ──"
  local viewer="${CI_DIR}/viewer-values.yaml" cdr="http://${RELEASE_NAME}"
  local render wrong=0 case setting want management admitted got
  local -a extra
  for case in "|${cdr}:8080/ferroehr/rest/|${cdr}:8080/management/|8080" \
              "config.api.base_path=/cdr/openehr/v1|${cdr}:8080/cdr/|${cdr}:8080/management/|8080" \
              "config.management.base_path=/ops|${cdr}:8080/ferroehr/rest/|${cdr}:8080/ops/|8080" \
              "config.management.listen=0.0.0.0:9464|${cdr}:8080/ferroehr/rest/|${cdr}:9464/management/|8080,9464"; do
    IFS='|' read -r setting want management admitted <<<"$case"
    extra=()
    [[ -z "$setting" ]] || extra=(--set-string "$setting")
    if ! render="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$viewer" \
                   ${extra[@]+"${extra[@]}"} -s templates/viewer.yaml 2>&1)"; then
      red "  viewer: the viewer overlay no longer renders${setting:+ with ${setting}}:"
      printf '%s\n' "$render" | sed -n 1,4p
      FAIL=1
      return
    fi
    got="$(printf '%s' "$render" | yq -r 'select(.kind == "Deployment") | .spec.template.spec.containers[0].env[] | select(.name == "FERROEHR_VIEWER__CDR__BASE_URL") | .value')"
    [[ "$got" == "$want" ]] \
      || { red "  viewer${setting:+ with ${setting}}: the CDR base URL is '${got}', not ${want}"; wrong=1; }
    got="$(printf '%s' "$render" | yq -r 'select(.kind == "Deployment") | .spec.template.spec.containers[0].env[] | select(.name == "FERROEHR_VIEWER__CDR__MANAGEMENT_BASE_URL") | .value')"
    [[ "$got" == "$management" ]] \
      || { red "  viewer${setting:+ with ${setting}}: the management URL is '${got}', not ${management}"; wrong=1; }
    got="$(printf '%s' "$render" | yq -r 'select(.kind == "NetworkPolicy") | [.spec.egress[] | select(.to[0].podSelector.matchLabels["app.kubernetes.io/name"] == "ferroehr") | .ports[].port] | join(",")')"
    [[ "$got" == "$admitted" ]] \
      || { red "  viewer${setting:+ with ${setting}}: egress to the CDR is '${got}', not ${admitted}"; wrong=1; }
  done
  for case in "|" "https://ehr.example.org|https://ehr.example.org/ferroehr/rest/"; do
    IFS="|" read -r setting want <<<"$case"
    got="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$viewer" \
             --set-string "config.server.public_base_url=${setting}" -s templates/viewer.yaml |
           yq -r 'select(.kind == "Deployment") | .spec.template.spec.containers[0].env[] | select(.name == "FERROEHR_VIEWER__CDR__PUBLIC_BASE_URL") | .value')"
    [[ "$got" == "$want" ]] \
      || { red "  viewer with config.server.public_base_url '${setting}': the public CDR URL is '${got}', not '${want}'"; wrong=1; }
  done
  if [[ "$wrong" -eq 0 ]]; then
    echo "  viewer: the CDR base URL is the product root, the management URL names the listener that serves it, and egress admits their ports alone"
  else
    FAIL=1
  fi
}
viewer_cdr_gate

# ── The viewer trusts a private issuer CA only when one is named ────────────
# viewer.auth.oidc.caExistingSecret mounts the Secret's key as a file and names
# it in `[oidc.tls] trust_roots_file`, or in `trust_roots_without_revocation_file`
# under caRevocation=none; unset, neither variable nor the volume renders. Both
# halves are read from the render.
viewer_oidc_ca_gate() {
  bold "── viewer: the issuer's CA when one is named ───────────"
  local viewer="${CI_DIR}/viewer-values.yaml" render wrong=0 roots unchecked volume secret revocation case
  local -a oidc=(--set viewer.auth.oidc.enabled=true
                 --set viewer.auth.oidc.issuer=https://issuer.example/realms/ferroehr
                 --set viewer.auth.oidc.clientId=ferroehr)
  for case in "" issuer-ca issuer-ca:none; do
    secret="${case%%:*}"
    revocation="${case#*:}"
    [[ "$revocation" != "$case" ]] || revocation=""
    local -a extra=("${oidc[@]}")
    [[ -z "$secret" ]] || extra+=(--set "viewer.auth.oidc.caExistingSecret=${secret}")
    [[ -z "$revocation" ]] || extra+=(--set "viewer.auth.oidc.caRevocation=${revocation}")
    if ! render="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$viewer" \
                   "${extra[@]}" -s templates/viewer.yaml 2>&1)"; then
      red "  viewer: the OIDC overlay no longer renders${secret:+ with caExistingSecret=$secret}:"
      printf '%s\n' "$render" | sed -n 1,4p
      FAIL=1
      return
    fi
    roots="$(printf '%s' "$render" | yq -r 'select(.kind == "Deployment") | .spec.template.spec.containers[0].env[] | select(.name == "FERROEHR_VIEWER__OIDC__TLS__TRUST_ROOTS_FILE") | .value')"
    unchecked="$(printf '%s' "$render" | yq -r 'select(.kind == "Deployment") | .spec.template.spec.containers[0].env[] | select(.name == "FERROEHR_VIEWER__OIDC__TLS__TRUST_ROOTS_WITHOUT_REVOCATION_FILE") | .value')"
    volume="$(printf '%s' "$render" | yq -r 'select(.kind == "Deployment") | .spec.template.spec.volumes[] | select(.name == "oidc-ca") | .secret.secretName')"
    if [[ -z "$secret" ]]; then
      [[ -z "$roots" && -z "$unchecked" && -z "$volume" ]] \
        || { red "  viewer, no CA named: the issuer CA still renders ('${roots}', '${unchecked}', '${volume}')"; wrong=1; }
    elif [[ "$revocation" == none ]]; then
      [[ -z "$roots" && "$unchecked" == "/etc/ferroehr-viewer-oidc-ca/ca.crt" ]] \
        || { red "  viewer, caRevocation=none: trust_roots_file is '${roots}' and trust_roots_without_revocation_file '${unchecked}'"; wrong=1; }
      [[ "$volume" == "$secret" ]] \
        || { red "  viewer, CA named: the oidc-ca volume reads '${volume}', not ${secret}"; wrong=1; }
    else
      [[ "$roots" == "/etc/ferroehr-viewer-oidc-ca/ca.crt" && -z "$unchecked" ]] \
        || { red "  viewer, CA named: trust_roots_file is '${roots}', not /etc/ferroehr-viewer-oidc-ca/ca.crt"; wrong=1; }
      [[ "$volume" == "$secret" ]] \
        || { red "  viewer, CA named: the oidc-ca volume reads '${volume}', not ${secret}"; wrong=1; }
    fi
  done
  if [[ "$wrong" -eq 0 ]]; then
    echo "  viewer: the issuer's CA is mounted only when viewer.auth.oidc.caExistingSecret is set, in the key caRevocation names"
  else
    FAIL=1
  fi
}
viewer_oidc_ca_gate

# ── The server trusts a private issuer CA only when one is named ────────────
# auth.caExistingSecret mounts the Secret's key as a file and names it in
# `[auth.tls] trust_roots_file`, or in `trust_roots_without_revocation_file`
# under caRevocation=none; unset, neither variable nor the volume renders.
server_issuer_ca_gate() {
  bold "── server: the issuer's CA when one is named ───────────"
  local render wrong=0 ca_file unchecked volume secret revocation case
  for case in "" issuer-ca issuer-ca:none; do
    secret="${case%%:*}"
    revocation="${case#*:}"
    [[ "$revocation" != "$case" ]] || revocation=""
    local -a extra=()
    [[ -z "$secret" ]] || extra+=(--set "auth.caExistingSecret=${secret}")
    [[ -z "$revocation" ]] || extra+=(--set "auth.caRevocation=${revocation}")
    if ! render="$(helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" \
                   -f "${CI_DIR}/default-values.yaml" ${extra[@]+"${extra[@]}"} \
                   -s templates/deployment.yaml 2>&1)"; then
      red "  server: the chart no longer renders${secret:+ with auth.caExistingSecret=$secret}:"
      printf '%s\n' "$render" | sed -n 1,4p
      FAIL=1
      return
    fi
    ca_file="$(printf '%s' "$render" | yq -r '.spec.template.spec.containers[0].env[] | select(.name == "FERROEHR__AUTH__TLS__TRUST_ROOTS_FILE") | .value')"
    unchecked="$(printf '%s' "$render" | yq -r '.spec.template.spec.containers[0].env[] | select(.name == "FERROEHR__AUTH__TLS__TRUST_ROOTS_WITHOUT_REVOCATION_FILE") | .value')"
    volume="$(printf '%s' "$render" | yq -r '.spec.template.spec.volumes[] | select(.name == "issuer-ca") | .secret.secretName')"
    if [[ -z "$secret" ]]; then
      [[ -z "$ca_file" && -z "$unchecked" && -z "$volume" ]] \
        || { red "  server, no CA named: the issuer CA still renders ('${ca_file}', '${unchecked}', '${volume}')"; wrong=1; }
    elif [[ "$revocation" == none ]]; then
      [[ -z "$ca_file" && "$unchecked" == "/etc/ferroehr-issuer-ca/ca.crt" ]] \
        || { red "  server, caRevocation=none: trust_roots_file is '${ca_file}' and trust_roots_without_revocation_file '${unchecked}'"; wrong=1; }
      [[ "$volume" == "$secret" ]] \
        || { red "  server, CA named: the issuer-ca volume reads '${volume}', not ${secret}"; wrong=1; }
    else
      [[ "$ca_file" == "/etc/ferroehr-issuer-ca/ca.crt" && -z "$unchecked" ]] \
        || { red "  server, CA named: ca_file is '${ca_file}', not /etc/ferroehr-issuer-ca/ca.crt"; wrong=1; }
      [[ "$volume" == "$secret" ]] \
        || { red "  server, CA named: the issuer-ca volume reads '${volume}', not ${secret}"; wrong=1; }
    fi
  done
  if [[ "$wrong" -eq 0 ]]; then
    echo "  server: the issuer's CA is mounted only when auth.caExistingSecret is set, in the key caRevocation names"
  else
    FAIL=1
  fi
}
server_issuer_ca_gate

# The journal of withdrawals (#8361) is on the operator's own claim, never on the
# database's volume, and only when one is named.
recovery_gate() {
  bold "── server: the journal of withdrawals ──────────────────"
  local render wrong=0 want
  local -a base=("$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "${CI_DIR}/default-values.yaml" -s templates/deployment.yaml)
  local -a journal=(--set recovery.journalExistingClaim=journal --set recovery.keyExistingSecret=sealed --set config.recovery.keep_days=90)
  local -a one=(--set replicaCount=1 --set strategy.type=Recreate --set strategy.rollingUpdate=null)
  render="$(helm template "${base[@]}" 2>&1)" || wrong=1
  if grep -qiF journal <<<"$render"; then red "  no claim named: a journal still renders"; wrong=1; fi
  # Two pods at once mount the claim in each of these, so each is refused alone.
  for want in replicaCount=2 autoscaling.enabled=true strategy.type=RollingUpdate; do
    if helm template "${base[@]}" "${journal[@]}" "${one[@]}" --set "$want" >/dev/null 2>&1; then
      red "  ${want}: renders with a journal nobody said is shared"; wrong=1
    fi
  done
  helm template "${base[@]}" "${journal[@]}" --set recovery.journalShared=true >/dev/null 2>&1 \
    || { red "  a shared journal does not render under a rolling update"; wrong=1; }
  if ! render="$(helm template "${base[@]}" "${journal[@]}" "${one[@]}" 2>&1)"; then
    red "  the chart does not render with a journal:"; sed -n 1,4p <<<"$render"; FAIL=1; return
  fi
  want='journal|sealed|/var/lib/ferroehr-journal|/var/lib/ferroehr-journal|/etc/ferroehr-journal-key/journal-key'
  # shellcheck disable=SC2016 # the variables are yq's
  render="$(yq -r '.spec.template.spec as $pod | $pod.containers[0] as $server
    | [($pod.volumes[] | select(.name == "journal") | .persistentVolumeClaim.claimName),
       ($pod.volumes[] | select(.name == "journal-key") | .secret.secretName),
       ($server.volumeMounts[] | select(.name == "journal") | .mountPath),
       ($server.env[] | select(.name == "FERROEHR__RECOVERY__JOURNAL_DIR") | .value),
       ($server.env[] | select(.name == "FERROEHR__RECOVERY__KEY_FILE") | .value)] | join("|")' <<<"$render")"
  [[ "$render" == "$want" ]] || { red "  the journal renders '${render}', not ${want}"; wrong=1; }
  if [[ "$wrong" -eq 0 ]]; then
    echo "  server: the journal is on the named claim, under the named key, and only when one is named"
  else
    FAIL=1
  fi
}
recovery_gate

# The schema gate needs kubeconform (pinned in .tool-versions). Locally its
# absence is a note; in CI it is a FAILURE, because the check once read nothing
# and answered 0 (#8064).
SCHEMAS=0
if command -v kubeconform >/dev/null 2>&1; then
  SCHEMAS=1
  bash "${SCRIPT_DIR}/gates/manifest-schemas.sh" --self-test || FAIL=1
elif [[ "${CI:-}" == "true" ]]; then
  red "kubeconform: not installed — CI must install the pinned kubeconform"
  red "(deploy/helm/.tool-versions)"
  FAIL=1
else
  echo "kubeconform: not installed — skipping the manifest schema gate"
fi

for case in "${CASES[@]}"; do
  label="${case%%:*}"
  values="${case##*:}"
  bold "── ${label} ───────────────────────────────────────────────"

  echo "helm lint:"
  helm lint "$CHART_DIR" -f "$values"

  rendered="$(mktemp)"
  helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values" > "$rendered"

  echo "YAML validity:"
  yaml_ok "$rendered"

  echo "security gate:"
  assert_security "$rendered"
  assert_selector_stable "$rendered"

  echo "config keys:"
  if unknown_keys="$(bash "$(dirname "$0")/gates/config-keys.sh" "$rendered" "$RELEASE_NAME")"; then
    echo "  every key in ferroehr.toml and every FERROEHR__ variable is a key of ferroehr.default.toml"
  else
    red "  config-keys gate FAILED for ${label}:"
    printf '%s\n' "$unknown_keys" | sed 's/^/    /'
    FAIL=1
  fi

  if [[ "$SCHEMAS" -eq 1 ]]; then
    echo "manifest schemas:"
    bash "${SCRIPT_DIR}/gates/manifest-schemas.sh" "$rendered" || {
      red "  the manifest schema gate FAILED for ${label}"
      FAIL=1
    }
  fi

  golden="${GOLDEN_DIR}/${label}.yaml"
  if [[ "$GOLDEN_SKEW" -eq 1 ]]; then
    red "golden ${label}: SKIPPED — running helm ${ACTUAL_HELM}, goldens are pinned to ${PINNED_HELM}."
    red "  Run with PATH=\"\$(scripts/helm-pinned.sh path):\$PATH\" for helm ${PINNED_HELM}, or bump ${PIN_FILE} AND re-run with --update in the same change."
    FAIL=1
  elif [[ "$UPDATE" -eq 1 ]]; then
    cp "$rendered" "$golden"
    green "golden updated: ${golden}"
  elif [[ -f "$golden" ]]; then
    if diff -u "$golden" "$rendered" > /tmp/golden.diff 2>&1; then
      green "golden matches: ${golden}"
    else
      red "golden DRIFT for ${label} — re-run with --update if intended:"
      head -40 /tmp/golden.diff
      FAIL=1
    fi
  else
    red "golden missing: ${golden} — run: deploy/helm/validate.sh --update"
    FAIL=1
  fi
  rm -f "$rendered"
done

# ── The Artifact Hub metadata set is DECIDED, so a change must be deliberate ──
# Every supported annotation was adjudicated (#2206): six are set here, three are
# injected per release by the publish lane, and the rest are declined in a
# comment block above `annotations:` with the reason. That record is only worth
# keeping if it cannot drift, so the set is pinned: adding an annotation without
# recording the decision, or losing one silently, fails here.
bold "Artifact Hub metadata is the decided set"
expected_annotations="artifacthub.io/category
artifacthub.io/images
artifacthub.io/license
artifacthub.io/links
artifacthub.io/maintainers
artifacthub.io/screenshots"
actual_annotations="$(yq -r '.annotations | keys | .[]' "$CHART_DIR/Chart.yaml" | sort)"
if [[ "$actual_annotations" != "$expected_annotations" ]]; then
  red "  Artifact Hub annotation set changed — decide it on the record (#2206), then update this list"
  diff <(printf '%s\n' "$expected_annotations") <(printf '%s\n' "$actual_annotations") || true
  exit 1
fi
# The listing logo is a Chart.yaml field, not an annotation, and its absence is
# invisible except on the published page.
[[ -n "$(yq -r '.icon // ""' "$CHART_DIR/Chart.yaml")" ]] || {
  red "  Chart.yaml has no icon — Artifact Hub renders a placeholder without one"
  exit 1
}
echo "  annotations are the decided set, and the listing icon is present"

# ── the chart README is GENERATED, so it is drift-checked, not reviewed ───────
# helm-docs renders README.md from README.md.gotmpl + the `# --` comments in
# values.yaml. A hand-edited README, or a new value documented nowhere, is drift:
# the values table is the chart's published reference (it is the front page on a
# registry and on Artifact Hub), and a table that disagrees with values.yaml is
# worse than no table. Skipped with a note when helm-docs is absent, so the rest
# of this script still runs locally. Under --update the regenerated README is
# kept, like the goldens; without it the drift is reported and undone.
echo
if command -v helm-docs >/dev/null 2>&1; then
  README="${CHART_DIR}/README.md"
  if [[ -f "$README" ]]; then
    before="$(mktemp)"; cp "$README" "$before"
    helm-docs --chart-search-root "$CHART_DIR" --template-files README.md.gotmpl \
      >/dev/null 2>&1
    if diff -u "$before" "$README" > /tmp/readme.diff 2>&1; then
      green "chart README matches values.yaml"
    elif [[ "$UPDATE" -eq 1 ]]; then
      green "chart README regenerated: ${README}"
    else
      red "chart README DRIFT — README.md is generated; regenerate it with:"
      red "  helm-docs --chart-search-root ${CHART_DIR} --template-files README.md.gotmpl"
      head -40 /tmp/readme.diff
      cp "$before" "$README"
      FAIL=1
    fi
    rm -f "$before"
  else
    red "chart README missing: ${README} — it is published metadata, and Artifact"
    red "Hub renders it as the listing body; generate it with helm-docs."
    FAIL=1
  fi
else
  # Locally a missing helm-docs is a note; in CI it is a FAILURE (#2806): the
  # self-skip is how the v4.0.5 README shipped a release stale — the lane ran
  # green with the one check that would have caught it silently absent.
  if [[ "${CI:-}" == "true" ]]; then
    red "helm-docs: not installed — CI must install the pinned helm-docs"
    red "(deploy/helm/.tool-versions); a silent skip is how a stale README ships."
    FAIL=1
  else
    printf '%s\n' "helm-docs: not installed — skipping the chart README drift check"
  fi
fi

# ── the published chart-version pins follow the chart version ────────────────
# `helm install … --version X.Y.Z` is pinned in README.md and in the book's
# Kubernetes page. A chart bump that leaves them behind teaches an operator to
# pull the previous chart. `scripts/checks/docs-claims.sh` caught that, but only
# as a separate CI job, so every chart bump of this cycle went red there after
# this script had said green (#3405). The pins are now part of what `--update`
# regenerates, and a stale one fails here.
echo
CHART_VERSION="$(awk '$1=="version:"{print $2; exit}' "${CHART_DIR}/Chart.yaml")"
[[ -n "$CHART_VERSION" ]] || { red "no version in ${CHART_DIR}/Chart.yaml"; exit 1; }
for page in "${REPO_ROOT}/README.md" "${REPO_ROOT}/website/book/src/installation/kubernetes.md"; do
  rel="${page#"${REPO_ROOT}/"}"
  [[ -f "$page" ]] || { red "chart-version pin page missing: ${rel}"; FAIL=1; continue; }
  stale="$(grep -ohE -- '--version +[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?' "$page" | awk '{print $2}' | sort -u | grep -vxF "$CHART_VERSION" || true)"
  if [[ -z "$stale" ]]; then
    green "${rel}: chart pins are ${CHART_VERSION}"
  elif [[ "$UPDATE" -eq 1 ]]; then
    tmp="$(mktemp)"
    sed -E "s/(--version )[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?/\1${CHART_VERSION}/g" "$page" > "$tmp"
    mv "$tmp" "$page"
    green "${rel}: rewrote the chart pins $(echo "$stale" | tr '\n' ' ')to ${CHART_VERSION}"
  else
    red "${rel}: pins chart --version $(echo "$stale" | tr '\n' ' ')— Chart.yaml says ${CHART_VERSION}"
    red "  fix: deploy/helm/validate.sh --update"
    FAIL=1
  fi
done

# ── What a green run above does NOT mean ─────────────────────────────────────
# Printed unconditionally, on success and on failure. It is the direct answer to
# #2159: every committed overlay was rendering, linting and matching its golden
# while none of them produced a configuration the server accepts, and the reason
# nobody noticed is that a green run here reads like a working deployment.
bold "── not checked by this script ───────────────────────────"
cat <<'BOUNDARY'
  This script renders. It never runs the server, and never talks to a cluster.
  It therefore cannot tell you any of the following, and a green result above
  must not be read as evidence of them:

    * that the server ACCEPTS the rendered ferroehr.toml — the types of the
      keys it carries and the semantic rules validated at boot (an auth mechanism,
      a real Argon2id PHC string, the SMART
      requirements). Run: deploy/helm/ci/boot-check.sh   [CI: chart-boot]
    * that the image the chart selects UNDERSTANDS those keys. `appVersion` and
      the chart's config defaults move on different clocks, so a key added
      in-tree can be rejected by the released image.
      Run: FERROEHR_IMAGE=ghcr.io/ferrohealth/ferroehr:<tag> \
             deploy/helm/ci/boot-check.sh   [CI: the release pipeline's chart leg, on a tag]
    * that a pod STARTS, migrates the database, passes its probes and serves a
      request — config validation opens no socket. Run: the k8s-test skill
      (.claude/skills/k8s-test/) against a real cluster.
    * that the values are semantically sensible for a real deployment: that the
      issuer exists, the broker is reachable, the S3 bucket resolves, the
      NetworkPolicy egress rules actually match the peers in use.
    * anything about the CHART's behaviour under `helm upgrade`, or about
      resource sizing, scheduling or autoscaling behaviour under load.
BOUNDARY

echo
if [[ "$FAIL" -eq 0 ]]; then
  green "ALL RENDER CHECKS PASSED (see 'not checked' above)"
else
  red "VALIDATION FAILED"
  exit 1
fi

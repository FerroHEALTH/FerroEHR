#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# Boot every committed values overlay against a real ferroehr image.
#
# WHY this exists separately from deploy/helm/validate.sh: that script proves a
# render is well-formed, hardened and byte-stable, and none of those properties
# imply the server ACCEPTS what was rendered. Issue #2159 is the whole argument —
# all three overlays rendered clean, passed lint, matched their goldens, and not
# one of them produced a configuration the server would start on. The only thing
# that can tell you is the server, so this runs it.
#
# What it replays, per overlay — the complete delivery surface, not just the file:
#   * the ConfigMap's ferroehr.toml (and, when the configuration holds a secret
#     the chart cannot route, the Secret's copy instead) mounted at /etc/ferroehr;
#   * every `config.files` entry beside it;
#   * every file-shaped key of the chart's Secret, with its REAL rendered value,
#     mounted at /etc/ferroehr-secrets — an overlay's own credential fixtures are
#     the thing under test (a 15-byte HMAC secret is a boot failure, and a
#     placeholder written in its place would hide exactly that);
#   * every FERROEHR__* environment variable the Deployment declares, resolving
#     `valueFrom.secretKeyRef` against the chart's Secret.
# The one value that is synthesized is the DSN, which by design comes from a
# Secret the operator owns and this repository therefore does not carry.
#
# What it does NOT do: reach a database, an issuer, a broker or an object store.
# `config check` loads, merges and validates; it opens no socket. A live install
# is the k8s-test skill (.claude/skills/k8s-test/).
#
# Usage:
#   deploy/helm/ci/boot-check.sh                       # every deployment overlay:
#                                                      # ci/ and the chart's values-*.yaml
#   deploy/helm/ci/boot-check.sh path/to/values.yaml   # just this one
#   FERROEHR_IMAGE=ferroehr:local deploy/helm/ci/boot-check.sh
#
# FERROEHR_SKEW_UNSET is the one escape, for judging the chart against a
# RELEASED image between releases: a comma-separated list of `config.*` paths to
# unset, for keys the chart carries that the image predates. It is loud, it is
# never used by CI (which builds the image from the tree, so no key can be too
# new), and it can only REMOVE configuration — it cannot make a bad value pass.
#   FERROEHR_IMAGE=ghcr.io/ferrohealth/ferroehr:6.0.0-rc18 \
#   FERROEHR_SKEW_UNSET=config.database.migrations deploy/helm/ci/boot-check.sh
#
# Requires docker and helm. The CI lane is `chart-boot` in .github/workflows/ci.yml.

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CHART_DIR="$(cd "${SCRIPT_DIR}/../ferroehr" && pwd)"
CI_DIR="$SCRIPT_DIR"
IMAGE="${FERROEHR_IMAGE:-ghcr.io/ferrohealth/ferroehr:main}"
RELEASE_NAME="ferroehr"
NAMESPACE="ferroehr"

# Overlays that are NOT deployments and are therefore not booted. Each one is
# named with its reason: an unaccounted values file is an error below, so a new
# overlay cannot be added and silently skipped — which is the recurrence this
# whole lane exists to prevent.
#
#   secret-leak-values.yaml — a search fixture for validate.sh's secret-leak
#   gate. Its values are deliberately unusable sentinels (`$argon2id$SENTINEL…`
#   is not a PHC string), because the gate greps for them; making it bootable
#   would mean giving it real credentials and losing the attribution the
#   sentinels buy.
#   unknown-config-key-values.yaml — a search fixture for validate.sh's
#   config-keys gate: it sets a key the server configuration does not define,
#   so the server refuses it by design.
declare -a NOT_A_DEPLOYMENT=(
  "secret-leak-values.yaml"
  "unknown-config-key-values.yaml"
)

declare -a SKEW_ARGS=()
if [[ -n "${FERROEHR_SKEW_UNSET:-}" ]]; then
  IFS=',' read -r -a SKEW_PATHS <<< "$FERROEHR_SKEW_UNSET"
  for skew_path in "${SKEW_PATHS[@]}"; do
    SKEW_ARGS+=(--set "${skew_path}=null")
  done
fi

red()   { printf '\033[31m%s\033[0m\n' "$*"; }
green() { printf '\033[32m%s\033[0m\n' "$*"; }
bold()  { printf '\033[1m%s\033[0m\n' "$*"; }
indented() { local file="$1"; sed 's/^/    /' "$file"; }

command -v helm   >/dev/null 2>&1 || { red "helm not found on PATH";   exit 1; }
command -v docker >/dev/null 2>&1 || { red "docker not found on PATH"; exit 1; }

# The FerroPIX chart dependency, at the version and digest Chart.lock records.
helm dependency build "$CHART_DIR" >/dev/null

# ── Split a rendered Secret/ConfigMap into one file per key ──────────────────
# Handles both scalar (`key: "value"`) and block (`key: |`) entries, keyed by the
# object's metadata.name so an external Secret is never confused with the
# chart's own. There is no Python in this repo and no yq on a bare runner.
split_data() {
  local rendered="$1" want_name="$2" outdir="$3"
  mkdir -p "$outdir"
  awk -v want="$want_name" -v outdir="$outdir" '
    function unquote(s) {
      if (s ~ /^".*"$/) {
        s = substr(s, 2, length(s) - 2)
        gsub(/\\"/, "\"", s)
        gsub(/\\\\/, "\\", s)
      }
      return s
    }
    /^---[[:space:]]*$/ { name = ""; indata = 0; key = ""; next }
    /^  name: / && !indata { name = $2; next }
    /^(stringData|data):[[:space:]]*$/ { indata = (name == want); key = ""; next }
    # Any other top-level key closes the data block.
    /^[^[:space:]]/ { indata = 0; key = "" }
    indata {
      # A comment inside the data block is not a key. Only inside: a comment in
      # a block scalar is content and is indented past this test.
      if (!block && $0 ~ /^  #/) { next }
      if (match($0, /^  [^ #][^:]*:/)) {
        k = substr($0, 3, RLENGTH - 3)
        rest = substr($0, RLENGTH + 1)
        sub(/^[[:space:]]+/, "", rest)
        if (rest == "|" || rest == "|-" || rest == "|+" || rest == ">" || rest == ">-") {
          key = k; printf "" > (outdir "/" key)
          block = 1
        } else {
          key = k; block = 0
          printf "%s", unquote(rest) > (outdir "/" key)
          close(outdir "/" key)
          key = ""
        }
        next
      }
      if (key != "" && block && match($0, /^    /)) {
        print substr($0, 5) >> (outdir "/" key)
        next
      }
      if (key != "") { close(outdir "/" key); key = "" }
    }
  ' "$rendered"
}

# ── Replay the Deployment's environment ──────────────────────────────────────
# Reads the `name<TAB>kind<TAB>value` lines of ENVLIST into REPLAYED_ENV as
# `-e NAME=VALUE` docker arguments. A `secret` line takes the REAL value the
# chart's env Secret rendered into SECDIR under its key, then removes that file,
# since an env-valued key is no file the server reads. Only a key the chart did
# not render (an operator-owned Secret) gets the placeholder. Before #5331 the
# `FERROEHR__*` files were deleted before this ran, so every env-valued secret
# arrived as the placeholder and the overlay's real value was never checked.
REPLAYED_ENV=()
replay_env() {
  local envlist="$1" secdir="$2" name kind value f
  REPLAYED_ENV=()
  while IFS=$'\t' read -r name kind value; do
    [[ -n "$name" ]] || continue
    case "$kind" in
      literal) REPLAYED_ENV+=(-e "${name}=${value}") ;;
      secret)
        if [[ -f "${secdir}/${value}" ]]; then
          REPLAYED_ENV+=(-e "${name}=$(cat "${secdir}/${value}")")
          rm -f "${secdir}/${value}"
        else
          # An EXTERNAL Secret the operator owns; the chart never rendered it.
          REPLAYED_ENV+=(-e "${name}=ci-boot-check-external-secret-value")
        fi
        ;;
      *)
        red "  ${name}: unknown env source '${kind}'; teach boot-check.sh about it"
        return 1
        ;;
    esac
  done < "$envlist"
  # An env-valued key no declared variable read is no file either.
  for f in "$secdir"/FERROEHR__*; do
    [[ -e "$f" ]] && rm -f "$f"
  done
  return 0
}

# ── Whether a rendered configuration selects the production posture ─────────
# `profile = "production"` under `[deployment]`, the key #5259 moved
# `deployment_profile` to; the rendered TOML indents a table's keys.
selects_production() {
  local config="$1"
  awk '/^[[:space:]]*\[/ { gsub(/[[:space:]]/, ""); table = $0; next }
       table == "[deployment]" && /^[[:space:]]*profile[[:space:]]*=[[:space:]]*"production"[[:space:]]*$/ { found = 1 }
       END { exit !found }' "$config"
}

# ── The posture selection's own proof, run before any overlay ────────────────
# The chart's production overlay is judged as production, and a sandbox
# render is not. Before #5341 the selection read `deployment_profile`, which no
# render has carried since #5259, so no overlay's production posture was judged.
posture_self_test() {
  local work; work="$(mktemp -d)"
  local profile rendered want got
  local -a overlay
  for profile in production sandbox; do
    rendered="${work}/${profile}.yaml"
    if [[ "$profile" == production ]]; then
      overlay=(-f "${CHART_DIR}/values-production.yaml" -f "${CI_DIR}/production-values.yaml")
      want=yes
    else
      overlay=(-f "${CI_DIR}/default-values.yaml")
      want=no
    fi
    if ! helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" "${overlay[@]}" > "$rendered" 2>"${work}/render.err"; then
      red "self-test: the ${profile} overlay does not render:"
      indented "${work}/render.err"
      rm -rf "$work"; return 1
    fi
    mkdir -p "${work}/${profile}"
    split_data "$rendered" "$RELEASE_NAME" "${work}/${profile}"
    split_data "$rendered" "${RELEASE_NAME}-config" "${work}/${profile}"
    got=no
    selects_production "${work}/${profile}/ferroehr.toml" && got=yes
    if [[ "$got" != "$want" ]]; then
      red "self-test: the ${profile} overlay selects production: ${got}, expected ${want}"
      rm -rf "$work"; return 1
    fi
  done
  rm -rf "$work"
  green "self-test: the production overlay is judged as production, a sandbox one is not"
  return 0
}

# ── The replay's own proof, run before any overlay ───────────────────────────
# An env-valued Secret key reaches the server with its rendered value: the
# server accepts a well-formed audit feed URL and refuses a malformed one, so a
# replay that substituted the placeholder would fail the first case and pass the
# second for the wrong reason. A key the chart never rendered takes the
# placeholder.
self_test() {
  local work; work="$(mktemp -d)"
  local secdir="${work}/secrets" cfgdir="${work}/etc"
  mkdir -p "$secdir" "$cfgdir"
  cat > "${cfgdir}/ferroehr.toml" <<'TOML'
[deployment]
profile = "sandbox"
[auth]
enabled = false
[database]
url = "postgres://ferroehr_clinical:pw@postgres:5432/ferroehr"
[record]
subject_index = "local"
[audit.fhir_feed]
TOML
  local key="FERROEHR__AUDIT__FHIR_FEED__ENDPOINT__URL"
  printf '%s\t%s\t%s\n' "$key" secret "$key" "FERROEHR__UNRENDERED" secret "FERROEHR__UNRENDERED" > "${work}/env"
  local case_value expect outcome
  for case_value in "https://arr:pw@arr.example.com/fhir" "not a url"; do
    printf '%s' "$case_value" > "${secdir}/${key}"
    replay_env "${work}/env" "$secdir" || { rm -rf "$work"; return 1; }
    if [[ " ${REPLAYED_ENV[*]} " != *" ${key}=${case_value} "* ]]; then
      red "self-test: ${key} was not replayed with its rendered value '${case_value}'"
      rm -rf "$work"; return 1
    fi
    if [[ " ${REPLAYED_ENV[*]} " != *" FERROEHR__UNRENDERED=ci-boot-check-external-secret-value "* ]]; then
      red "self-test: a key the chart never rendered did not take the placeholder"
      rm -rf "$work"; return 1
    fi
    if [[ -e "${secdir}/${key}" ]]; then
      red "self-test: the env-valued key was left behind as a secret file"
      rm -rf "$work"; return 1
    fi
    expect=accepted; [[ "$case_value" == "not a url" ]] && expect=refused
    if docker run --rm -v "${cfgdir}:/etc/ferroehr:ro" \
         -e FERROEHR_CONFIG=/etc/ferroehr/ferroehr.toml -e "${key}=${case_value}" \
         --entrypoint /usr/local/bin/ferroehr "$IMAGE" config check > "${work}/check.log" 2>&1; then
      outcome=accepted
    else
      outcome=refused
    fi
    if [[ "$outcome" != "$expect" ]]; then
      red "self-test: ${IMAGE} ${outcome} the replayed feed URL '${case_value}', expected ${expect}:"
      indented "${work}/check.log"
      rm -rf "$work"; return 1
    fi
  done
  rm -rf "$work"
  green "self-test: an env-valued Secret key reaches the server with its rendered value"
  return 0
}

boot_one() {
  local values="$1"
  local label; label="$(basename "${values%%,*}" .yaml)"
  bold "── ${label} ──────────────────────────────────────────────"

  local work; work="$(mktemp -d)"
  local cfgdir="${work}/etc-ferroehr"
  local secdir="${work}/etc-ferroehr-secrets"
  mkdir -p "$cfgdir" "$secdir"

  local all="${work}/all.yaml"
  if ! helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values" \
       ${SKEW_ARGS[@]+"${SKEW_ARGS[@]}"} > "$all" 2>"${work}/render.err"; then
    red "  render FAILED — this is a chart/values error, not a boot failure:"
    indented "${work}/render.err"
    return 1
  fi

  # The env replay below must see the CDR Deployment's environment and NOTHING
  # else. The chart renders a second workload (the viewer, an OPTIONAL
  # separate binary with its own config root and its own `FERROEHR_VIEWER__…`
  # grammar — app/ferroehr-viewer/src/config/mod.rs), and handing one workload's
  # environment to another image is not a boot check of anything: the CDR's
  # strict sweep refuses `FERROEHR_VIEWER__CDR__BASE_URL` as an unknown key and
  # reports a crash-loop for a deployment that runs correctly.
  local cdr="${work}/cdr-deployment.yaml"
  if ! helm template "$RELEASE_NAME" "$CHART_DIR" -n "$NAMESPACE" -f "$values" \
       ${SKEW_ARGS[@]+"${SKEW_ARGS[@]}"} --show-only templates/deployment.yaml \
       > "$cdr" 2>/dev/null; then
    red "  the chart rendered no templates/deployment.yaml — nothing to boot"
    return 1
  fi

  # /etc/ferroehr — the ConfigMap's ferroehr.toml, or the Secret's copy when the
  # configuration holds something the chart could not route out of it.
  split_data "$all" "$RELEASE_NAME" "$cfgdir"
  split_data "$all" "${RELEASE_NAME}-config" "$cfgdir"
  if [[ ! -s "${cfgdir}/ferroehr.toml" ]]; then
    red "  no ferroehr.toml was rendered by either the ConfigMap or the config Secret"
    return 1
  fi

  # /etc/ferroehr-secrets — the chart's own file-shaped secret keys, at their
  # real rendered values. A `FERROEHR__…`-spelled key is environment, not a file.
  split_data "$all" "${RELEASE_NAME}-env" "$secdir"

  # The Deployment's declared environment. `value:` literals pass through;
  # `valueFrom.secretKeyRef` resolves against the chart Secret already split
  # above, so a key that only exists as environment still arrives.
  #
  # Any OTHER env source is refused rather than ignored: the strict boot-time
  # sweep refuses an unknown FERROEHR_ variable, so an unreplayed source is a
  # variable this check never presents — a silent hole of exactly the kind that
  # let #2159 through. Adding a source here means teaching this parser about it.
  if grep -qE '^ +(envFrom:|.*(configMapKeyRef|fieldRef|resourceFieldRef):)' "$cdr"; then
    red "  the Deployment declares an environment source this check cannot replay"
    red "  (envFrom / configMapKeyRef / fieldRef); teach boot-check.sh about it"
    return 1
  fi
  local envlist="${work}/env"
  # The server container's environment only: the definitions init container
  # carries a copy of it, and replaying both would hand the second copy of a
  # secret key the placeholder.
  awk '
    /^      initContainers:/ { ininit = 1; inenv = 0; next }
    /^      [a-zA-Z]/ { ininit = 0 }
    ininit { next }
    /^          env:/ { inenv = 1; next }
    inenv && /^          [a-zA-Z]/ { inenv = 0 }
    !inenv { next }
    /^            - name: / { name = $3; pending = "" ; next }
    /^              value: / {
      v = $0; sub(/^              value: /, "", v)
      if (v ~ /^".*"$/) { v = substr(v, 2, length(v) - 2) }
      print name "\tliteral\t" v; name = ""; next
    }
    /^                  key: / { if (name != "") { print name "\tsecret\t" $2; name = "" } }
  ' "$cdr" > "$envlist"

  replay_env "$envlist" "$secdir" || return 1
  local -a docker_env=()
  [[ "${#REPLAYED_ENV[@]}" -eq 0 ]] || docker_env=("${REPLAYED_ENV[@]}")

  # Every `*_FILE` path the environment or the TOML points at must exist. The
  # DSN is the one the chart deliberately does not carry.
  local paths
  paths="$( { grep -oE '/etc/ferroehr-secrets/[A-Za-z0-9._-]+' "$envlist" "${cfgdir}/ferroehr.toml" || true; } | sed 's#.*/etc/ferroehr-secrets/#/etc/ferroehr-secrets/#' | sort -u)"
  local p base
  for p in $paths; do
    base="$(basename "$p")"
    [[ -e "${secdir}/${base}" ]] && continue
    case "$base" in
      db.url) printf 'postgres://ferroehr_clinical:pw@postgres:5432/ferroehr?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt' > "${secdir}/${base}" ;;
      # Every stand-in verifies the server, as a production DSN must (#7115).
      # A storage domain's own DSN (#3343). Without a stand-in here, no ci
      # overlay could set database.<domain>.existingSecret without failing this
      # check, so the branch that gives each domain its own credential would
      # stay unexercised by construction.
      storage.clinical.url|storage.party.url|storage.audit.url)
        printf 'postgres://ferroehr_%s:pw@postgres:5432/ferroehr?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt' \
          "$(printf '%s' "$base" | cut -d. -f2)" > "${secdir}/${base}" ;;
      # The credential that prepares the schema (#3224), for the same reason:
      # an overlay setting database.migrateExistingSecret would otherwise fail
      # this check, leaving the branch that separates preparation from the
      # runtime credentials unexercised.
      db.migrate_url)
        printf 'postgres://ferroehr_migrator:pw@postgres:5432/ferroehr?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt' > "${secdir}/${base}" ;;
      # The migrator of a domain on a cluster of its own (#3762), which
      # database.<domain>.migrateExistingSecret supplies.
      storage.migrate.clinical.url|storage.migrate.party.url|storage.migrate.audit.url)
        printf 'postgres://ferroehr_migrator:pw@postgres-%s:5432/ferroehr?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt' \
          "$(printf '%s' "$base" | cut -d. -f3)" > "${secdir}/${base}" ;;
      *)
        red "  ${p} is referenced but no rendered Secret key supplies it"
        return 1
        ;;
    esac
  done

  echo "  config files:  $(find "$cfgdir" -type f -exec basename {} \; | tr '\n' ' ')"
  echo "  secret files:  $(find "$secdir" -type f -exec basename {} \; | tr '\n' ' ')"
  echo "  environment:   $(cut -f1 "$envlist" | tr '\n' ' ')"

  local log="${work}/check.log"
  # `${a[@]+"${a[@]}"}`: macOS ships bash 3.2, where expanding an EMPTY array
  # under `set -u` is an unbound-variable error rather than nothing.
  if docker run --rm \
       -v "${cfgdir}:/etc/ferroehr:ro" \
       -v "${secdir}:/etc/ferroehr-secrets:ro" \
       ${docker_env[@]+"${docker_env[@]}"} \
       --entrypoint /usr/local/bin/ferroehr "$IMAGE" config check > "$log" 2>&1; then
    green "  ${IMAGE} accepts ${label}"
    indented "$log"
    if selects_production "${cfgdir}/ferroehr.toml"; then
      production_posture "$work" "$cfgdir" "$secdir" ${docker_env[@]+"${docker_env[@]}"} || return 1
    fi
    rm -rf "$work"
    return 0
  fi
  red "  ${IMAGE} REFUSES ${label} — a deployment with these values crash-loops:"
  indented "$log"
  if grep -q 'unknown configuration key' "$log"; then
    red "  'unknown configuration key' is usually SKEW, not a bad overlay: the chart"
    red "  carries a key this image predates. Re-run against an image built from this"
    red "  tree before changing the chart."
  fi
  red "  rendered configuration kept at ${work}"
  return 1
}

# ── A production overlay must clear the server's own posture evaluation ──────
# `config check` validates keys and values and never evaluates
# [deployment] profile = "production", which refuses at boot only after the pools
# connect. `ferroehr report` evaluates the same posture and, with no database
# reachable (`--network none`), falls back to the configuration alone. So this
# judges every separation the configuration decides, and NOT the two the server
# measures over live connections: shared_cluster (each pool's
# pg_control_system().system_identifier) and migrate_on_runtime_credential for a
# domain relocated to another database. Those stay the k8s-test skill's.
production_posture() {
  local work="$1" cfgdir="$2" secdir="$3"
  shift 3
  local report="${work}/report.json" refused gaps accepted
  command -v jq >/dev/null 2>&1 || { red "  jq not found on PATH; the production posture is not judged"; return 1; }
  if ! docker run --rm --network none \
       -v "${cfgdir}:/etc/ferroehr:ro" \
       -v "${secdir}:/etc/ferroehr-secrets:ro" \
       "$@" \
       --entrypoint /usr/local/bin/ferroehr "$IMAGE" report --output - \
       > "$report" 2> "${work}/report.err"; then
    red "  ${IMAGE} could not write the deployment report:"
    indented "${work}/report.err"
    return 1
  fi
  if [[ "$(jq -r '.deployment.profile' "$report")" != "production" ]]; then
    red "  the server does not read deployment.profile as production"
    return 1
  fi
  gaps="$(jq -r '.deployment.gaps | join(" ")' "$report")"
  accepted="$(jq -r '.deployment.accepted | join(" ")' "$report")"
  refused="$(jq -r '.deployment as $d | [$d.gaps[] | select(. as $g | $d.accepted | index($g) | not)] | join(" ")' "$report")"
  if [[ -n "$refused" ]]; then
    red "  production REFUSES to boot on: ${refused} (accepted: ${accepted:-none})"
    return 1
  fi
  green "  production posture: open gaps [${gaps:-none}], each accepted by name"
  echo "    not judged here: shared_cluster and a relocated domain's schema preparation,"
  echo "    which the server measures over live database connections"
}

bold "image: ${IMAGE}"
if [[ "${#SKEW_ARGS[@]}" -gt 0 ]]; then
  red "SKEW MODE: unsetting ${FERROEHR_SKEW_UNSET} — those keys are NOT judged."
  red "  Only correct against an image that genuinely predates them; CI never does this."
fi
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker pull -q "$IMAGE" >/dev/null || {
  red "could not obtain ${IMAGE}; set FERROEHR_IMAGE to an image that exists"
  exit 1
}

declare -a TARGETS=()
if [[ $# -gt 0 ]]; then
  TARGETS=("$@")
else
  # Enumerate rather than list: a values file added to ci/ is booted, or is
  # declared not-a-deployment above with a reason. Nothing is skipped silently.
  # The chart's own overlays (values-*.yaml beside values.yaml) ship to users,
  # so they are deployments too.
  # The production one leaves a choice to the site, so it is booted with the choice of
  # ci/production-values.yaml on top, which alone is no deployment.
  for f in "$CI_DIR"/*-values.yaml "$CHART_DIR"/values-*.yaml; do
    [[ "$f" != "$CI_DIR/production-values.yaml" ]] || continue
    skip=0
    for excluded in "${NOT_A_DEPLOYMENT[@]}"; do
      [[ "$(basename "$f")" == "$excluded" ]] && skip=1
    done
    [[ "$f" != "$CHART_DIR/values-production.yaml" ]] || f="$f,$CI_DIR/production-values.yaml"
    [[ "$skip" -eq 1 ]] || TARGETS+=("$f")
  done
  echo "not booted (declared not a deployment): ${NOT_A_DEPLOYMENT[*]}"
fi
[[ "${#TARGETS[@]}" -gt 0 ]] || { red "no values files to boot"; exit 1; }

self_test || { red "the environment replay is broken; no overlay is judged"; exit 1; }
posture_self_test || { red "the production posture selection is broken; no overlay is judged"; exit 1; }

FAILED=()
for values in "${TARGETS[@]}"; do
  boot_one "$values" || FAILED+=("$(basename "${values%%,*}")")
done

echo
if [[ "${#FAILED[@]}" -eq 0 ]]; then
  green "ALL ${#TARGETS[@]} OVERLAY(S) BOOT"
  exit 0
fi
red "REFUSED BY THE SERVER: ${FAILED[*]}"
exit 1

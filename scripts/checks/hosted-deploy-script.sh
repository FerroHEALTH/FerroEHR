#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The hosted box's deploy script is real shell, and it is linted like real shell
# (#2974).
#
# WHY IT NEEDS A GUARD AT ALL. `deploy.sh` lives inside `cloud-init.yaml` as a
# `write_files` content block, which is where shellcheck never looks: the file
# is YAML, and no Rust test, no rustfmt run and no actionlint pass reads a
# string inside it. It is also the ONE command the CI deploy key may run, so a
# defect there is a box that stops taking deploys — the failure mode with the
# most expensive recovery on this host, because the fix has to be typed over
# SSH.
#
# So the block is extracted to a real file and linted. The extraction is also
# the check: a `write_files` entry that stops writing `deploy.sh`, or a block
# that stops being a bash script, fails here.
#
# It also checks the OTHER half of the contract: the posture files the script
# extracts from the image must actually be baked into it, so docker/Dockerfile
# must COPY every path the script reads out of /opt/sandbox-posture.
#
# What it deliberately does NOT check: that a real deploy works. Only a deploy
# proves that, and `deploy/hosted/README.md` says which properties only a
# deploy can show.
#
# Usage:
#   scripts/checks/hosted-deploy-script.sh
#   scripts/checks/hosted-deploy-script.sh --self-test
set -euo pipefail

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"
guard_known_flags "[--self-test]" "--self-test" "$@"

cd "$(dirname "$0")/../.."

readonly CLOUD_INIT=deploy/hosted/cloud-init.yaml
readonly SCRIPT_PATH=/opt/ferroehr-sandbox/deploy.sh

# The `content: |` block of the `write_files` entry whose `path:` is
# $SCRIPT_PATH, dedented by the block's own indentation. cloud-init's schema
# fixes the shape (https://cloudinit.readthedocs.io/en/latest/reference/modules.html
# — Write Files), so awk over it beats a YAML dependency this repository does
# not otherwise need in shell.
extract() {
  local file="$1"
  awk -v want="  - path: $SCRIPT_PATH" '
    $0 == want { entry = 1; next }
    entry && /^[[:space:]]*content: \|/ { body = 1; next }
    body {
      if ($0 == "") { print ""; next }
      if (indent == 0) {
        match($0, /^[[:space:]]*/)
        indent = RLENGTH
      }
      if (match($0, /^[[:space:]]*/) && RLENGTH < indent) { exit }
      print substr($0, indent + 1)
      next
    }
    entry && /^  - / { entry = 0 }
  ' "$file"
}

# One extracted script: non-empty, a bash shebang, syntactically valid, and
# clean under shellcheck at the default severity floor.
check() {
  local cloud_init="$1"
  local script
  script="$(mktemp)"
  # shellcheck disable=SC2064 # the path is expanded now, on purpose
  trap "rm -f '$script'" RETURN

  extract "$cloud_init" > "$script"
  if [[ ! -s "$script" ]]; then
    echo "::error::$cloud_init writes no non-empty $SCRIPT_PATH content block" >&2
    return 1
  fi
  if [[ "$(head -n 1 "$script")" != "#!/usr/bin/env bash" ]]; then
    echo "::error::the extracted $SCRIPT_PATH does not open with a bash shebang" >&2
    head -n 1 "$script" >&2
    return 1
  fi
  bash -n "$script" || {
    echo "::error::the extracted $SCRIPT_PATH is not valid bash" >&2
    return 1
  }
  shellcheck --shell=bash "$script" || {
    echo "::error::shellcheck refuses the $SCRIPT_PATH embedded in $cloud_init" >&2
    return 1
  }
  return 0
}

# The compose file reads posture paths in place, out of the ferroehr image it
# mounts (FerroTERM's seed, the FerroPIX seed script), so each of those must be
# baked too: a COPY of the same-named file from deploy/hosted/, or a COPY whose
# destination is that path.
compose_paths_baked() {
  local compose="$1" dockerfile="$2" f base rc=0
  while IFS= read -r f; do
    base="${f##*/}"
    if ! grep -qE "(deploy/hosted/${base}([[:space:]]|\$)|/opt/sandbox-posture/${base}/?([[:space:]]|\$))" "$dockerfile"; then
      echo "::error::$compose reads ${f} out of the ferroehr image, but $dockerfile bakes nothing there" >&2
      rc=1
    fi
  done < <(grep -oE '/opt/sandbox-posture/[A-Za-z0-9._-]+' "$compose" | sort -u)
  return "$rc"
}
# The verb contract (#4372): the verbs the script's `case` admits, the list its
# `verbs` verb answers, and every verb a caller names must agree, because the
# script on the box does not update itself and its callers run from main.
# $1 the extracted script, $2.. the caller files.
verb_contract() {
  local script="$1" admitted answered called v rc=0
  shift
  admitted="$(sed -nE 's/^  ([a-z|]+)\) ;;$/\1/p' "$script" | sed -n 1p | tr '|' '\n' | sort -u | paste -sd' ' -)"
  answered="$(sed -nE 's/^  echo "verbs ([a-z ]+)"$/\1/p' "$script" | tr ' ' '\n' | sort -u | paste -sd' ' -)"
  if [[ -z "$admitted" || "$admitted" != "$answered" ]]; then
    echo "::error::the deploy script admits '${admitted}' and its verbs verb answers '${answered}'; the two lists must be the same" >&2
    return 1
  fi
  # shellcheck disable=SC2016 # the literal $HOST is the caller's text being matched
  called="$(grep -hoE '(remote-command|verb): [a-z]+$|SSH_ORIGINAL_COMMAND=[a-z]+|"deploy@\$HOST" [a-z]+' "$@" \
    | sed -E 's/.*[:= ]//' | sort -u)"
  for v in $called; do
    if [[ " $admitted " != *" $v "* ]]; then
      echo "::error::a caller of the deploy script names the verb '$v', which the script does not offer ($admitted)" >&2
      rc=1
    fi
  done
  return "$rc"
}

# The seed's subjects (#5409): the `identities` verb of script $1 runs on a
# stand-in box holding the sandbox configuration $2, with a `docker` that
# answers the way $3 (ferropix-seed.sh) does, and every EHR_STATUS body
# scripts/sandbox/reseed.sh renders from that answer must name a pseudonym
# namespace $2 declares in privacy.subject_namespaces, with a UUID id. The
# 5.7.0 CDR refuses any other subject, and a verb that answered `provider local`
# reached the box before anything else saw it.
seed_subjects() {
  local script="$1" toml="$2" seed="$3" work clinical namespaces f ns id rc=0
  work="$(mktemp -d)"
  # shellcheck disable=SC2064 # the path is expanded now, on purpose
  trap "rm -rf '$work'" RETURN
  mkdir "$work/box" "$work/bin" "$work/bodies"
  cp "$toml" "$work/box/ferroehr.sandbox.toml"
  clinical="$(sed -n 's/^clinical="\(.*\)"$/\1/p' "$seed")"
  if [[ -z "$clinical" ]]; then
    echo "::error::$seed names no clinical pseudonym namespace" >&2
    return 1
  fi
  if ! grep -qx 'cd /opt/ferroehr-sandbox' "$script"; then
    echo "::error::the deploy script no longer changes into /opt/ferroehr-sandbox, so the stand-in box cannot run it" >&2
    return 1
  fi
  sed "s|^cd /opt/ferroehr-sandbox\$|cd '$work/box'|" "$script" > "$work/deploy.sh"
  # The FerroPIX one-shot's answer, in ferropix-seed.sh's output form.
  cat > "$work/bin/docker" <<EOF
#!/usr/bin/env bash
set -euo pipefail
[[ "\$*" == "compose --profile seed run --rm -T ferropix-seed" ]] || { echo "stand-in docker: \$*" >&2; exit 1; }
echo "provider ihe"
echo "pseudonym_namespace $clinical"
n=0
while IFS= read -r subject; do
  n=\$((n + 1))
  printf 'subject %s 00000000-0000-4000-8000-%012d\n' "\$subject" "\$n"
done
EOF
  chmod +x "$work/bin/docker"
  if ! jq -r '.ehrs[].subject, .marker.subject' scripts/sandbox/seed/manifest.json \
    | SSH_ORIGINAL_COMMAND=identities PATH="$work/bin:$PATH" bash "$work/deploy.sh" > "$work/identities"; then
    echo "::error::the identities verb failed on the stand-in box" >&2
    return 1
  fi
  SANDBOX_IDENTITIES="$work/identities" bash scripts/sandbox/reseed.sh --render-ehrs "$work/bodies" || return 1
  namespaces="$(yq -p toml -o json '.privacy.subject_namespaces // []' "$toml")"
  for f in "$work"/bodies/*.json; do
    ns="$(jq -r '.subject.external_ref.namespace' "$f")"
    id="$(jq -r '.subject.external_ref.id.value' "$f")"
    if ! jq -e --arg ns "$ns" 'any(.[]; . == $ns)' <<< "$namespaces" > /dev/null; then
      echo "::error::the seed's ${f##*/} names the subject namespace '$ns', which $toml does not declare in privacy.subject_namespaces" >&2
      rc=1
    fi
    if ! [[ "$id" =~ ^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$ ]]; then
      echo "::error::the seed's ${f##*/} names the subject '$id', which is no UUID pseudonym" >&2
      rc=1
    fi
  done
  return "$rc"
}

# The SMART on openEHR launcher's posture (#7452): Caddy alone publishes a
# port, so the CDR's stays unpublished; the issuer that owns the CDR's
# namespace and Caddy join the fixed-name network the launcher's own project
# attaches to; the CDR's hop to the launcher runs on an internal network
# that only the issuer's namespace joins here, as ferroehr-cdr (#7522); both
# Caddy sites send the same security headers, and
# launch.ferrohealth.eu goes to the launcher; and the launch set the README
# documents is the manifest's, id for id. $1 compose, $2 Caddyfile, $3 README,
# $4 manifest.
launcher_posture() {
  local compose="$1" caddyfile="$2" readme="$3" manifest="$4" site block rc=0
  if [[ "$(yq -o json -I0 '[.services | to_entries[] | select(.value.ports) | .key]' "$compose")" != '["caddy"]' ]]; then
    echo "::error::$compose publishes a port on a service other than caddy; the CDR's port stays unpublished" >&2
    rc=1
  fi
  if [[ "$(yq '.networks.shared.name' "$compose")" != ferroehr-sandbox-shared || "$(yq '.networks.shared.external // false' "$compose")" != false ]]; then
    echo "::error::$compose declares no network shared named ferroehr-sandbox-shared that it creates itself" >&2
    rc=1
  fi
  if ! yq -e '.services.identity-issuer.networks.shared.aliases[] | select(. == "ferroehr")' "$compose" >/dev/null 2>&1 \
    || [[ "$(yq '.services.caddy.networks | has("shared")' "$compose")" != true ]]; then
    echo "::error::$compose does not put the issuer (as ferroehr) and caddy on the shared network" >&2
    rc=1
  fi
  if [[ "$(yq '.networks.launcher-cdr.name' "$compose")" != ferroehr-launcher-cdr \
    || "$(yq '.networks.launcher-cdr.internal' "$compose")" != true \
    || "$(yq -o json -I0 '[.services | to_entries[] | select([(.value.networks | select(tag == "!!seq") | .[]), (.value.networks | select(tag == "!!map") | keys | .[])] | any_c(. == "launcher-cdr")) | .key]' "$compose")" != '["identity-issuer"]' ]] \
    || ! yq -e '.services.identity-issuer.networks.launcher-cdr.aliases[] | select(. == "ferroehr-cdr")' "$compose" >/dev/null 2>&1; then
    echo "::error::$compose does not declare the internal network ferroehr-launcher-cdr with the issuer (as ferroehr-cdr) its only service" >&2
    rc=1
  fi
  for site in sandbox.ferroehr.eu launch.ferrohealth.eu; do
    block="$(awk -v open="$site {" '$0 == open { on = 1 } on { print } on && $0 == "}" { exit }' "$caddyfile")"
    if ! grep -qx $'\timport security_headers' <<< "$block"; then
      echo "::error::$caddyfile has no $site site that imports security_headers" >&2
      rc=1
    fi
    if [[ "$site" == launch.ferrohealth.eu ]] && ! grep -qx $'\treverse_proxy smart-launcher:8080' <<< "$block"; then
      echo "::error::$caddyfile does not proxy $site to smart-launcher:8080" >&2
      rc=1
    fi
  done
  # shellcheck disable=SC2016 # the backticks are the README's table text being matched
  if [[ "$(sed -nE 's/^\| [0-9]+ \| `([0-9a-f-]{36})` \| `([a-z0-9-]+)` \|.*/\1 \2/p' "$readme")" \
    != "$(jq -r '.ehrs[] | "\(.ehr_id) \(.subject)"' "$manifest")" ]]; then
    echo "::error::the launch set in $readme is not the ehr_id and subject list of $manifest" >&2
    rc=1
  fi
  return "$rc"
}

# The viewer believes Caddy at its fixed address, the CDR believes Caddy and the
# viewer at theirs, and neither believes anything wider (#8108, #8119). Every
# container on their network has a fixed address, since Docker could give one
# without it the address of another. $1 compose, $2 the CDR's and $3 the
# viewer's configuration.
proxy_addresses() {
  local compose="$1" cdr="$2" viewer="$3" caddy_at viewer_at loose rc=0
  caddy_at="$(yq '.services.caddy.networks.front.ipv4_address // ""' "$compose")"
  viewer_at="$(yq '.services.viewer.networks.front.ipv4_address // ""' "$compose")"
  if [[ -z "$caddy_at" ]] || ! grep -Fxq "trusted_proxies = [\"$caddy_at\"]" "$viewer"; then
    echo "::error::$viewer does not name Caddy's address in $compose (${caddy_at:-none}) as its one trusted proxy" >&2
    rc=1
  fi
  if [[ -z "$viewer_at" ]] || ! grep -Fxq "trusted_proxies = [\"$caddy_at\", \"$viewer_at\"]" "$cdr"; then
    echo "::error::$cdr does not name Caddy (${caddy_at:-none}) and the viewer (${viewer_at:-none}) of $compose as its trusted proxies" >&2
    rc=1
  fi
  loose="$(yq -o=json '.services' "$compose" | jq -r 'to_entries[]
    | select((.value.networks // {}) | if type == "array" then index("front") != null
        else has("front") and .front.ipv4_address == null end) | .key')"
  if [[ -n "$loose" ]]; then
    echo "::error::$compose puts these on the front network without a fixed address: ${loose//$'\n'/, }" >&2
    rc=1
  fi
  return "$rc"
}

readonly VERB_CALLERS=(
  .github/actions/hosted-deploy/action.yml
  .github/workflows/sandbox-reseed.yml
  .github/workflows/hosted-deploy.yml
  .github/workflows/release.yml
  deploy/hosted/sandbox-ferropix-rollout.sh
)

if ! command -v shellcheck >/dev/null 2>&1; then
  echo "::error::shellcheck is not installed, so this guard would pass vacuously" >&2
  echo "install it (https://github.com/koalaman/shellcheck#installing) and re-run." >&2
  exit 1
fi

if [[ "${1:-}" == "--self-test" ]]; then
  # A seeded shell defect must be caught, and the committed file must pass.
  scratch="$(mktemp -d)"
  # shellcheck disable=SC2064 # the path is expanded now, on purpose
  trap "rm -rf '$scratch'" EXIT
  seeded="$scratch/cloud-init.yaml"
  {
    echo '#cloud-config'
    echo 'write_files:'
    echo "  - path: $SCRIPT_PATH"
    echo '    content: |'
    echo '      #!/usr/bin/env bash'
    echo '      set -euo pipefail'
    # shellcheck disable=SC2016  # the literal unquoted $1 IS the seeded defect
    echo '      cat $1'
  } > "$seeded"
  if check "$seeded" >/dev/null 2>&1; then
    echo "::error::the self-test's unquoted \$1 was not caught" >&2
    exit 1
  fi
  check "$CLOUD_INIT" >/dev/null
  printf '    entrypoint: ["sh", "/image/opt/sandbox-posture/unbaked.sh"]\n' > "$scratch/compose.yml"
  if compose_paths_baked "$scratch/compose.yml" docker/Dockerfile >/dev/null 2>&1; then
    echo "::error::the self-test's unbaked compose posture path was not caught" >&2
    exit 1
  fi
  compose_paths_baked deploy/hosted/docker-compose.yml docker/Dockerfile >/dev/null
  {
    echo '  deploy|wipe) ;;'
    echo '  echo "verbs deploy wipe"'
  } > "$scratch/deploy.sh"
  printf '        remote-command: restart\n' > "$scratch/caller.yml"
  if verb_contract "$scratch/deploy.sh" "$scratch/caller.yml" >/dev/null 2>&1; then
    echo "::error::the self-test's caller of a verb the script lacks was not caught" >&2
    exit 1
  fi
  printf '  echo "verbs deploy"\n' > "$scratch/answer"
  { echo '  deploy|wipe) ;;'; cat "$scratch/answer"; } > "$scratch/deploy.sh"
  if verb_contract "$scratch/deploy.sh" /dev/null >/dev/null 2>&1; then
    echo "::error::the self-test's verbs answer that disagrees with the case was not caught" >&2
    exit 1
  fi
  extract "$CLOUD_INIT" > "$scratch/committed.sh"
  verb_contract "$scratch/committed.sh" "${VERB_CALLERS[@]}" >/dev/null
  # An identities verb of an older release (#5409): it reads a configuration key
  # the CDR does not have, answers `provider local`, and names the seed's
  # subjects outside every pseudonym namespace.
  cat > "$scratch/local-branch" <<'EOF'
  if ! grep -qE '^provider = "ihe"' ferroehr.sandbox.toml; then echo "provider local"; exit 0; fi
EOF
  awk -v branch="$scratch/local-branch" '
    { print }
    $0 == "if [[ \"$verb\" == \"identities\" ]]; then" { while ((getline line < branch) > 0) print line }
  ' "$scratch/committed.sh" > "$scratch/local.sh"
  if ! grep -q 'echo "provider local"' "$scratch/local.sh"; then
    echo "::error::the self-test could not seed the provider-local identities verb" >&2
    exit 1
  fi
  if seed_subjects "$scratch/local.sh" deploy/hosted/ferroehr.sandbox.toml deploy/hosted/ferropix-seed.sh >/dev/null 2>&1; then
    echo "::error::the self-test's identities verb that answers provider local was not caught" >&2
    exit 1
  fi
  seed_subjects "$scratch/committed.sh" deploy/hosted/ferroehr.sandbox.toml deploy/hosted/ferropix-seed.sh >/dev/null
  # The launcher's posture (#7452, #7522): a published CDR port, a launcher
  # network with a route out or a second service, a launch site without the
  # security headers and a launch set the README misnames are each caught.
  readonly LAUNCHER_FILES=(deploy/hosted/docker-compose.yml deploy/hosted/Caddyfile deploy/hosted/README.md scripts/sandbox/seed/manifest.json)
  yq '.services.ferroehr.ports = ["8080:8080"]' deploy/hosted/docker-compose.yml > "$scratch/ported.yml"
  sed '/^launch.ferrohealth.eu {$/,/^}$/{/import security_headers/d;}' deploy/hosted/Caddyfile > "$scratch/Caddyfile"
  yq '.networks.launcher-cdr.internal = false' deploy/hosted/docker-compose.yml > "$scratch/routed.yml"
  yq '.services.caddy.networks.launcher-cdr = {}' deploy/hosted/docker-compose.yml > "$scratch/joined.yml"
  jq '.ehrs[0].ehr_id = "00000000-0000-4000-8000-000000000000"' scripts/sandbox/seed/manifest.json > "$scratch/manifest.json"
  for seeded in "$scratch/ported.yml 1" "$scratch/routed.yml 1" "$scratch/joined.yml 1" "$scratch/Caddyfile 2" "$scratch/manifest.json 4"; do
    files=("${LAUNCHER_FILES[@]}")
    files[${seeded##* } - 1]="${seeded% *}"
    if launcher_posture "${files[@]}" >/dev/null 2>&1; then
      echo "::error::the self-test's seeded ${seeded% *} was not caught by the launcher posture check" >&2
      exit 1
    fi
  done
  launcher_posture "${LAUNCHER_FILES[@]}" >/dev/null
  # The trusted addresses: Caddy or the viewer moved, a container without a
  # fixed address, or a configuration that trusts the whole network.
  readonly TRUST_FILES=(deploy/hosted/docker-compose.yml deploy/hosted/ferroehr.sandbox.toml deploy/hosted/ferroehr-viewer.sandbox.toml)
  yq '.services.caddy.networks.front.ipv4_address = "10.213.0.5"' deploy/hosted/docker-compose.yml > "$scratch/moved.yml"
  yq '.services.viewer.networks.front.ipv4_address = "10.213.0.5"' deploy/hosted/docker-compose.yml > "$scratch/viewer-moved.yml"
  yq 'del(.services.identity-issuer.networks.front.ipv4_address)' deploy/hosted/docker-compose.yml > "$scratch/loose.yml"
  sed 's/^trusted_proxies = .*/trusted_proxies = ["10.213.0.0\/29"]/' deploy/hosted/ferroehr.sandbox.toml > "$scratch/cdr.toml"
  sed 's/^trusted_proxies = .*/trusted_proxies = ["10.213.0.0\/29"]/' deploy/hosted/ferroehr-viewer.sandbox.toml > "$scratch/viewer.toml"
  for seeded in "$scratch/moved.yml 1" "$scratch/viewer-moved.yml 1" "$scratch/loose.yml 1" "$scratch/cdr.toml 2" "$scratch/viewer.toml 3"; do
    files=("${TRUST_FILES[@]}")
    files[${seeded##* } - 1]="${seeded% *}"
    if proxy_addresses "${files[@]}" >/dev/null 2>&1; then
      echo "::error::the self-test's seeded ${seeded% *} was not caught by the check of the trusted addresses" >&2
      exit 1
    fi
  done
  proxy_addresses "${TRUST_FILES[@]}" >/dev/null
  echo "hosted-deploy-script: self-test OK (a seeded unquoted expansion, an unbaked compose path, a verb the script lacks, a verbs answer that disagrees, an identities verb whose seed names subjects outside privacy.subject_namespaces, a published CDR port, a launcher network with a route out or a second service, a launch site without the security headers and a misnamed launch set are caught, the committed files pass)."
  exit 0
fi

[[ -f "$CLOUD_INIT" ]] || { echo "::error::missing $CLOUD_INIT" >&2; exit 1; }
check "$CLOUD_INIT"

# Every /opt/sandbox-posture file the embedded script copies out of the image
# must be a path docker/Dockerfile actually bakes.
script_tmp="$(mktemp)"
extract "$CLOUD_INIT" > "$script_tmp"
missing=0
while IFS= read -r f; do
  base="${f##*/}"
  if ! grep -q "deploy/hosted/${base}" docker/Dockerfile; then
    echo "::error::the deploy script extracts ${f} but docker/Dockerfile does not COPY deploy/hosted/${base} into /opt/sandbox-posture" >&2
    missing=1
  fi
done < <(grep -oE '/opt/sandbox-posture/[A-Za-z0-9._-]+' "$script_tmp" | sort -u)
rm -f "$script_tmp"

compose_paths_baked deploy/hosted/docker-compose.yml docker/Dockerfile || missing=1

script_tmp="$(mktemp)"
extract "$CLOUD_INIT" > "$script_tmp"
verb_contract "$script_tmp" "${VERB_CALLERS[@]}" || missing=1
seed_subjects "$script_tmp" deploy/hosted/ferroehr.sandbox.toml deploy/hosted/ferropix-seed.sh || missing=1
rm -f "$script_tmp"
launcher_posture deploy/hosted/docker-compose.yml deploy/hosted/Caddyfile deploy/hosted/README.md \
  scripts/sandbox/seed/manifest.json || missing=1
proxy_addresses deploy/hosted/docker-compose.yml deploy/hosted/ferroehr.sandbox.toml \
  deploy/hosted/ferroehr-viewer.sandbox.toml || missing=1

# An explicit exit: bash before 4.1 does not stop on a failing [[ ]] under set -e.
if [[ "$missing" -ne 0 ]]; then
  exit 1
fi
echo "hosted-deploy-script: the $SCRIPT_PATH embedded in $CLOUD_INIT is shellcheck-clean, every posture path it reads is baked, every verb a caller names is one it offers, the seed names its subjects in privacy.subject_namespaces, and the launcher's posture holds: OK."

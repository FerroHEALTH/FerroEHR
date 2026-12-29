#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The deployment-conformance harness, Kubernetes platform (#2178).
#
# The compose harness (scripts/deploy-probe.sh) measures whether the software
# works when deployed. This one measures something compose cannot see: whether
# the CLUSTER applies what the chart asked for. `securityContext` is a request,
# admission is a separate judge, and a mounted secret that is never read looks
# exactly like one that is — so each of those is observed at its own far end,
# from the container runtime, the API server and the EndpointSlice rather than
# from the manifest we wrote.
#
# The database is a docker compose PostgreSQL on the host that the chart is
# pointed at (owner ruling): the chart provisions no database and takes an
# external DSN, so a host database is the faithful shape, and an in-cluster pod
# with no volume turns any restart into an empty database.
#
# Usage:
#   scripts/deploy-probe-k8s.sh                # install, probe, tear down
#   scripts/deploy-probe-k8s.sh --keep-up      # leave the release for poking at
#   scripts/deploy-probe-k8s.sh --production-only  # only the P-K8S-PROD-* family
#   scripts/deploy-probe-k8s.sh --bridge-only  # the release and the P-K8S-BRIDGE-* and P-K8S-HL7V2-* families
#   scripts/deploy-probe-k8s.sh --ehr-index-only  # the release and the P-K8S-INDEX-* family
#   scripts/deploy-probe-k8s.sh --lifecycle-only  # the release and the P-K8S-LIFE-* family
#   scripts/deploy-probe-k8s.sh --backup-only  # the release and the P-K8S-BACKUP-* family
#   scripts/deploy-probe-k8s.sh --posture-only  # the release and the families only the
#                                               # full run holds: runtime posture, pod
#                                               # security, service links, secrets,
#                                               # readiness, viewer, terminology and the
#                                               # original state
#   scripts/deploy-probe-k8s.sh --render-check # no cluster: render the production
#                                              # install this harness performs and
#                                              # assert it wires the three domains
#
# Env:
#   PROBE_K8S_IMAGE   repo:tag of the server image under probe. Defaults to a
#                     `dev-local` build if the node already has one, else the
#                     chart's appVersion. The chart's `config:` defaults track
#                     main while appVersion names the last release, so a key
#                     added since that release makes the appVersion image refuse
#                     to boot — that is a real finding, and P-K8S-BOOT reports it
#                     against the chart rather than hiding it.
#   PROBE_K8S_VIEWER_IMAGE
#                     repo:tag of the viewer image. Defaults to the
#                     chart's own (appVersion), which is what an operator
#                     enabling viewer.enabled gets.
#   K8S_TERM_INDEX_CLAIM
#                     name of an EXISTING PersistentVolumeClaim holding a
#                     FerroTERM index built off-cluster from a release you hold
#                     a licence for. Unset, the three P-K8S-TERM-INDEX-* probes
#                     are declared not exercised by name rather than run against
#                     an empty directory, which is not an index.
#   PROBE_K8S_POSTGRES_IMAGE
#                     repo:tag of the postgres image the backup jobs and the
#                     restore run. Defaults to the chart's own (appVersion).
#   PROBE_K8S_UPGRADE_IMAGE
#                     repo:tag of a second server image P-K8S-LIFE-UPGRADE
#                     upgrades the release to. Unset, the upgrade changes a
#                     value and keeps the image, and the record says so.
#   PROBE_K8S_NS      namespace (default ferroehr-probe; created and deleted).
#   PROBE_K8S_VALUES  an extra values file layered over every install, for a
#                     cluster that cannot run a chart default (a kind node in a
#                     podman VM cannot create the user-namespaced pods
#                     `hostUsers: false` asks for). The header prints it, and the
#                     posture probes then measure the overridden release, so a
#                     run with it is never a record of the chart's defaults. A
#                     release whose pods do not run with `hostUsers: false` is
#                     recorded as not exercised, by name.
#   PROBE_K8S_PROD_PORT_BASE
#                     first host port of the three PostgreSQL clusters the
#                     production probes bring up, one per storage domain
#                     (default 15441; the next two follow it).
#   PROBE_K8S_DB_HOST the address pods reach the host databases at, when none of
#                     the candidates the harness tries answers (a kind node on
#                     podman reaches the podman machine through the gateway of
#                     its `kind` network: `podman network inspect kind`).
#   PROBE_OUT         where the machine-readable record lands.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

KEEP_UP=0
RENDER_CHECK=0
PRODUCTION_ONLY=0
BRIDGE_ONLY=0
EHR_INDEX_ONLY=0
LIFECYCLE_ONLY=0
BACKUP_ONLY=0
POSTURE_ONLY=0
for arg in "$@"; do
  case "$arg" in
    --keep-up) KEEP_UP=1 ;;
    --render-check) RENDER_CHECK=1 ;;
    --production-only) PRODUCTION_ONLY=1 ;;
    --bridge-only) BRIDGE_ONLY=1 ;;
    --ehr-index-only) EHR_INDEX_ONLY=1 ;;
    --lifecycle-only) LIFECYCLE_ONLY=1 ;;
    --backup-only) BACKUP_ONLY=1 ;;
    --posture-only) POSTURE_ONLY=1 ;;
    *) echo "usage: $0 [--keep-up] [--production-only | --bridge-only | --ehr-index-only | --lifecycle-only | --backup-only | --posture-only] | --render-check" >&2; exit 2 ;;
  esac
done

PROBE_TMP="$(mktemp -d)"
export PROBE_TMP
# The probe family the report names.
readonly PROBE_FAMILY=kubernetes
PROBE_OUT="${PROBE_OUT:-docs/conformance/deployment/kubernetes.json}"
# shellcheck disable=SC2034  # read by the sourced kubernetes.sh helpers
COMPOSE_PROJECT="ferroehr-probe-k8s"

# shellcheck source=scripts/deploy-probes/lib.sh
. scripts/deploy-probes/lib.sh
# shellcheck source=scripts/deploy-probes/kubernetes.sh
. scripts/deploy-probes/kubernetes.sh
# shellcheck source=scripts/deploy-probes/kubernetes_ehr_index.sh
. scripts/deploy-probes/kubernetes_ehr_index.sh
# shellcheck source=scripts/deploy-probes/kubernetes_bridge_hl7v2.sh
. scripts/deploy-probes/kubernetes_bridge_hl7v2.sh
# shellcheck source=scripts/deploy-probes/kubernetes_lifecycle.sh
. scripts/deploy-probes/kubernetes_lifecycle.sh
# shellcheck source=scripts/deploy-probes/kubernetes_backup.sh
. scripts/deploy-probes/kubernetes_backup.sh
# shellcheck source=scripts/deploy-probes/kubernetes_ca_trust.sh
. scripts/deploy-probes/kubernetes_ca_trust.sh
# shellcheck source=scripts/deploy-probes/kubernetes_recovery.sh
. scripts/deploy-probes/kubernetes_recovery.sh

# ── The production overlay against three database clusters ────────────────────
# deploy/helm/ci/boot-check.sh has the server judge values-production.yaml from
# its configuration alone, which cannot see the two facts the server measures
# over live connections: `shared_cluster` (each domain pool's
# pg_control_system().system_identifier) and the database a relocated domain is
# prepared and verified in. These probes install the overlay against three
# compose PostgreSQL clusters, one per storage domain, read the posture back
# with `ferroehr report` inside the running pod, then point all three domains at one
# cluster and watch the boot refuse. No openEHR spec governs deployment
# posture; this is our own design.
K8S_PROD_NS="${K8S_NS}-production"
K8S_PROD_RELEASE="ferroehr"
K8S_PROD_PORT_BASE="${PROBE_K8S_PROD_PORT_BASE:-15441}"
K8S_PROD_DOMAINS=(clinical party audit)
K8S_PROD_VALUES="deploy/helm/ferroehr/values-production.yaml"
K8S_PROD_OVERRIDES="$PROBE_TMP/production-probe-values.yaml"
K8S_PROD_PASSWORD="probe-only-not-a-secret"
# The CA every cluster's certificate chains to, and where the overlay mounts it.
K8S_PROD_CA="$PROBE_TMP/probe-db-ca.crt"
K8S_PROD_CA_CONFIGMAP="probe-db-ca"
K8S_PROD_TLS_QUERY="sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt"

kp() { kubectl -n "$K8S_PROD_NS" "$@"; }

# The compose project, host port, login role and the group role it joins, per
# domain. The audit set grants to ferroehr_clinical
# (app/ferroehr/migrations/audit/0008_baseline_grants.sql), so the audit pool's login
# role joins that group.
k8s_prod_project() { printf '%s-prod-%s' "$COMPOSE_PROJECT" "$1"; }
k8s_prod_port() {
  local domain="$1" i
  for i in "${!K8S_PROD_DOMAINS[@]}"; do
    [[ "${K8S_PROD_DOMAINS[$i]}" == "$domain" ]] && { printf '%s' "$((K8S_PROD_PORT_BASE + i))"; return 0; }
  done
  return 1
}
k8s_prod_login() { printf 'probe_%s' "$1"; }
k8s_prod_group() {
  local domain="$1"
  case "$domain" in
    audit) printf 'ferroehr_clinical' ;;
    *) printf 'ferroehr_%s' "$domain" ;;
  esac
}

# k8s_prod_psql <cluster> <sql>: run SQL as the bootstrap superuser.
k8s_prod_psql() {
  local cluster="$1" sql="$2"
  docker compose -p "$(k8s_prod_project "$cluster")" exec -T ferroehr-postgres \
    psql -v ON_ERROR_STOP=1 -U postgres -d "${PG_INIT_DB:-ferroehr}" -tAc "$sql"
}

# k8s_prod_dsn <login> <password> <cluster>: TLS with the server's certificate
# checked against the probe CA and the host name pods reach it at.
k8s_prod_dsn() {
  local login="$1" password="$2" cluster="$3"
  printf 'postgres://%s:%s@%s:%s/%s?%s' "$login" "$password" "$K8S_DB_HOST" "$(k8s_prod_port "$cluster")" \
    "${PG_INIT_DB:-ferroehr}" "$K8S_PROD_TLS_QUERY"
}

# TLS on every cluster: each cluster's db-tls service certifies it for the
# address pods reach it at, and the pods trust the three CAs as one bundle.
# Each cluster refuses a connection without encryption from the network
# (`hostnossl ... reject`, PostgreSQL 19 documentation, section 20.1), so a
# boot over these DSNs is a boot over TLS, and `sslmode=verify-full` makes the
# client check the chain and the host name (section 32.19.1).
k8s_prod_tls() {
  local domain one="$PROBE_TMP/probe-db-ca.one"
  : > "$K8S_PROD_CA"
  for domain in "${K8S_PROD_DOMAINS[@]}"; do
    k8s_db_certify "$(k8s_prod_project "$domain")" "$one" || return 1
    cat "$one" >> "$K8S_PROD_CA"
  done
  for domain in "${K8S_PROD_DOMAINS[@]}"; do
    [[ "$(k8s_prod_psql "$domain" "SHOW ssl")" == on ]] || return 1
  done
}

# k8s_prod_plaintext_refused <cluster>: a TCP connection without encryption,
# on a valid login, is refused by the cluster itself. The client dials the
# published port on its own loopback, so the server sees a peer on its network
# (loopback inside the container stays trusted for the image's own tools).
k8s_prod_plaintext_refused() {
  local cluster="$1" out
  out="$(docker run --rm --network host "${FERROEHR_POSTGRES_IMAGE:-ghcr.io/ferrohealth/ferroehr-postgres:main}" \
    psql "host=127.0.0.1 port=$(k8s_prod_port "$cluster") sslmode=disable user=$(k8s_prod_login "$cluster") password=${K8S_PROD_PASSWORD} dbname=${PG_INIT_DB:-ferroehr}" \
    -tAc 'SELECT 1' 2>&1)" && return 1
  case "$out" in *"no encryption"*) return 0 ;; *) return 1 ;; esac
}

# k8s_record_host_users <namespace> <deployment>: a release whose pods share the
# node's user namespace leaves `hostUsers: false` unexercised, and the record
# says so by name rather than by silence.
k8s_record_host_users() {
  local namespace="$1" deployment="$2" host_users
  host_users="$(kubectl -n "$namespace" get deploy "$deployment" -o jsonpath='{.spec.template.spec.hostUsers}' 2>/dev/null)"
  [[ "$host_users" == false ]] && return 0
  uncovered "hostUsers: false, the pod's own user namespace (deployment $namespace/$deployment)" \
    "this run's pods do not set hostUsers: false (they carry '${host_users:-unset}', overrides: ${PROBE_K8S_VALUES:-none}), so they share the node's user namespace and the separation the chart default makes was not observed"
}

# The four logins on the clinical cluster, whose store the login of the image's
# init script made: ferroehr-db-logins reads a password file per login.
k8s_prod_separate() {
  docker compose -p "$(k8s_prod_project clinical)" exec -T -e PASSWORD="$K8S_PROD_PASSWORD" \
    -e PG_INIT_LOGIN_PASSWORDS=/tmp/logins ferroehr-postgres bash -ec '
      mkdir -p "$PG_INIT_LOGIN_PASSWORDS"
      for login in migrator clinical party verifier; do
        printf %s "$PASSWORD" > "$PG_INIT_LOGIN_PASSWORDS/ferroehr_$login"
      done
      ferroehr-db-logins' >"$PROBE_TMP/prod-logins.log" 2>&1
}

# Three clusters, each initialised on its own, so three system identifiers.
k8s_prod_db_up() {
  local domain
  for domain in "${K8S_PROD_DOMAINS[@]}"; do
    FERROEHR_BIND_HOST=0.0.0.0 FERROEHR_DB_PORT="$(k8s_prod_port "$domain")" \
      docker compose -p "$(k8s_prod_project "$domain")" \
      -f docker-compose.yml -f docker-compose.db-publish.yml \
      up -d ferroehr-postgres >/dev/null 2>&1 || return 1
  done
  for domain in "${K8S_PROD_DOMAINS[@]}"; do
    k8s_pg_ready "$(k8s_prod_project "$domain")" || return 1
  done
}

k8s_prod_db_down() {
  local domain
  for domain in "${K8S_PROD_DOMAINS[@]}"; do
    docker compose -p "$(k8s_prod_project "$domain")" down -v --remove-orphans >/dev/null 2>&1 || true
  done
}

# One login role per domain, a member of its domain's group role and of nothing
# else. Every login also exists on the clinical cluster, for the shared layout.
k8s_prod_roles() {
  local domain cluster login
  for domain in "${K8S_PROD_DOMAINS[@]}"; do
    for cluster in $(printf '%s\n' "$domain" clinical | sort -u); do
      login="$(k8s_prod_login "$domain")"
      k8s_prod_psql "$cluster" "DO \$\$ BEGIN
          IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '${login}') THEN
            CREATE ROLE ${login} LOGIN PASSWORD '${K8S_PROD_PASSWORD}' IN ROLE $(k8s_prod_group "$domain");
          END IF;
          IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'probe_verifier') THEN
            CREATE ROLE probe_verifier LOGIN PASSWORD '${K8S_PROD_PASSWORD}' IN ROLE ferroehr_verifier;
          END IF;
        END \$\$;" >/dev/null || return 1
    done
  done
}

# k8s_prod_secret <name> <dsn>: one DSN under the key `dsn`, replaced in place.
k8s_prod_secret() {
  local name="$1" dsn="$2"
  kp create secret generic "$name" --from-literal=dsn="$dsn" --dry-run=client -o yaml \
    | kp apply -f - >/dev/null
}

# k8s_prod_secrets <separate|shared|separated>: the credentials the overlay names,
# a runtime login per domain, the login the server verifies each cluster with,
# the clinical cluster's migrator, and the migrator of each other domain's
# cluster: the login the image's init script makes, which owns the database.
# `separate` puts each domain on its own cluster; `shared` puts all three on the
# clinical cluster, each still on its own login role; `separated` does the same on the logins ferroehr-db-logins
# makes.
k8s_prod_secrets() {
  local layout="$1" domain cluster login verifier=probe_verifier
  local migrator="${PG_INIT_USER:-ferroehr}" migrator_password="${PG_INIT_PASSWORD:-ferroehr}"
  if [[ "$layout" == separated ]]; then
    verifier=ferroehr_verifier migrator=ferroehr_migrator migrator_password="$K8S_PROD_PASSWORD"
  fi
  for domain in "${K8S_PROD_DOMAINS[@]}"; do
    cluster="$domain"
    [[ "$layout" == separate ]] || cluster=clinical
    login="$(k8s_prod_login "$domain")"
    [[ "$layout" == separated ]] && login="$(k8s_prod_group "$domain")"
    k8s_prod_secret "probe-db-${domain}" \
      "$(k8s_prod_dsn "$login" "$K8S_PROD_PASSWORD" "$cluster")" || return 1
    [[ "$domain" == clinical ]] && continue
    k8s_prod_secret "probe-db-${domain}-migrate" "$(k8s_prod_dsn "$migrator" "$migrator_password" "$cluster")" || return 1
  done
  k8s_prod_secret probe-db-migrate "$(k8s_prod_dsn "$migrator" "$migrator_password" clinical)" || return 1
  for domain in "${K8S_PROD_DOMAINS[@]}"; do
    cluster="$domain"
    [[ "$layout" == separate ]] || cluster=clinical
    k8s_prod_secret "probe-db-${domain}-verify" \
      "$(k8s_prod_dsn "$verifier" "$K8S_PROD_PASSWORD" "$cluster")" || return 1
  done
}

# The values the probe layers over values-production.yaml: the overlay's
# example Secret names replaced by the ones created above, its example identity
# provider's metadata replaced by the committed CNF test key set (the server
# reads an issuer at boot, and idp.example.com does not resolve), the image
# under probe, and no usage report from a probe instance. FerroPIX is off and
# the EHR index is the in-instance map: this harness measures the CDR's own
# separations, and FerroPIX would need a database, a sealing key and an issuer
# of its own. Every separation the overlay makes stays its own.
k8s_prod_overrides() {
  cat > "$K8S_PROD_OVERRIDES" <<YAML
usageReport:
  enabled: false
ferropix:
  enabled: false
# The overlay's only extra variable is the PIXm grant's client secret, which
# names a Secret no probe creates; with no PIXm endpoint nothing reads it.
extraEnv: []
config:
  # The choice the overlay leaves to the site: this probe goes without a journal.
  deployment:
    accepts: [plaintext_listener, merges_not_followed, withdrawals_not_kept]
  record:
    subject_index: local
  pixm: null
  # The overlay names its identity provider by URL; the probe hands that issuer
  # its key set as a file, so no boot reads a provider it cannot reach.
  auth:
    issuer:
      idp:
        jwks_file: /etc/ferroehr/probe-jwks.json
  files:
    probe-jwks.json: |
$(sed 's/^/      /' docs/conformance/party/smart/jwks.json)
image:
  repository: ${PROBE_K8S_IMAGE_REPO}
  tag: "${PROBE_K8S_IMAGE_TAG}"
  pullPolicy: IfNotPresent
database:
  caConfigMap: ${K8S_PROD_CA_CONFIGMAP}
  caConfigMapKey: ca.crt
  existingSecret: probe-db-clinical
  existingSecretKey: dsn
  party: {existingSecret: probe-db-party, existingSecretKey: dsn,
    migrateExistingSecret: probe-db-party-migrate, migrateExistingSecretKey: dsn,
    verifyExistingSecret: probe-db-party-verify, verifyExistingSecretKey: dsn}
  audit: {existingSecret: probe-db-audit, existingSecretKey: dsn,
    migrateExistingSecret: probe-db-audit-migrate, migrateExistingSecretKey: dsn,
    verifyExistingSecret: probe-db-audit-verify, verifyExistingSecretKey: dsn}
  verifyExistingSecret: probe-db-clinical-verify
  verifyExistingSecretKey: dsn
migrations:
  job:
    existingSecret: probe-db-migrate
    existingSecretKey: dsn
YAML
}

k8s_prod_helm_args() {
  printf '%s\n' "$K8S_PROD_RELEASE" deploy/helm/ferroehr -n "$K8S_PROD_NS" \
    -f "$K8S_PROD_VALUES" -f "$K8S_PROD_OVERRIDES"
  [[ -n "${PROBE_K8S_VALUES:-}" ]] && printf '%s\n' -f "$PROBE_K8S_VALUES"
  return 0
}

# The newest server pod's log, the previous container's when it restarted: a
# refusing boot exits, and the log that names the refusal is the previous one.
k8s_prod_newest_log() {
  local pod
  pod="$(kp get pod -l "app.kubernetes.io/name=ferroehr,app.kubernetes.io/instance=${K8S_PROD_RELEASE}" \
    --sort-by=.metadata.creationTimestamp -o name 2>/dev/null | tail -1)"
  [[ -n "$pod" ]] || return 0
  { kp logs "$pod" --previous 2>/dev/null; kp logs "$pod" 2>/dev/null; } | tail -60
}

k8s_prod_teardown() {
  helm uninstall "$K8S_PROD_RELEASE" -n "$K8S_PROD_NS" >/dev/null 2>&1 || true
  kubectl delete namespace "$K8S_PROD_NS" --wait=false >/dev/null 2>&1 || true
  k8s_prod_db_down
}

probes_k8s_production() {
  bold "the production overlay against three database clusters"
  if ! k8s_prod_db_up; then
    uncovered "P-K8S-PROD-BOOT, P-K8S-PROD-SHARED and P-K8S-PROD-LOGINS" \
      "the three compose PostgreSQL clusters never became ready, a harness problem rather than a finding"
    return 0
  fi
  local domain ids
  ids="$(for domain in "${K8S_PROD_DOMAINS[@]}"; do
    k8s_prod_psql "$domain" "SELECT system_identifier FROM pg_control_system()"
  done | sort -u | grep -c .)"
  if [[ "$ids" -ne "${#K8S_PROD_DOMAINS[@]}" ]] || ! k8s_prod_roles; then
    uncovered "P-K8S-PROD-BOOT, P-K8S-PROD-SHARED and P-K8S-PROD-LOGINS" \
      "the harness could not stand up three clusters with three system identifiers and the domain login roles (identifiers seen: ${ids})"
    return 0
  fi
  if ! k8s_prod_tls; then
    uncovered "P-K8S-PROD-TLS, P-K8S-PROD-BOOT, P-K8S-PROD-SHARED and P-K8S-PROD-LOGINS" \
      "the harness could not certify the three clusters for the address pods reach them at, a harness problem rather than a finding"
    return 0
  fi
  kubectl create namespace "$K8S_PROD_NS" >/dev/null 2>&1 || true
  kp create configmap "$K8S_PROD_CA_CONFIGMAP" --from-file=ca.crt="$K8S_PROD_CA" \
    --dry-run=client -o yaml | kp apply -f - >/dev/null
  k8s_prod_overrides
  k8s_prod_secrets separate

  probe "P-K8S-PROD-TLS-REFUSE" "broken" "compose" "#3788" \
    "each of the three clusters refuses a connection without encryption, so only TLS reaches them"
  for domain in "${K8S_PROD_DOMAINS[@]}"; do
    k8s_prod_plaintext_refused "$domain" \
      || probe_fail "cluster ${domain} refuses sslmode=disable with 'no encryption'" "it did not" \
        "without the refusal a boot over these DSNs would not show that the hop is encrypted"
  done
  probe_done

  probe "P-K8S-PROD-BOOT" "working" "server" "#3692" \
    "the chart's migration Job prepares three clusters on their own migrators, and values-production.yaml then boots under production with migrate = verify, its only gaps plaintext_listener and withdrawals_not_kept, the first accepted by the overlay and the second by the site (the probe runs the in-instance index, so no merge of a patient index is missed)"
  local -a helm_args=()
  local line
  while IFS= read -r line; do helm_args+=("$line"); done < <(k8s_prod_helm_args)
  local report gaps accepted installed=0
  if helm status "$K8S_PROD_RELEASE" -n "$K8S_PROD_NS" >/dev/null 2>&1; then
    helm uninstall "$K8S_PROD_RELEASE" -n "$K8S_PROD_NS" --wait >/dev/null 2>&1
  fi
  if ! helm upgrade --install "${helm_args[@]}" --set usageReport.enabled=false --set ferropix.usageReport.enabled=false --timeout 6m >"$PROBE_TMP/prod-helm.log" 2>&1; then
    probe_fail "the release installed, its migration Job having prepared all three clusters" \
      "$(tail -4 "$PROBE_TMP/prod-helm.log")" \
      "a failed pre-install Job lands here: kubectl -n $K8S_PROD_NS logs job/${K8S_PROD_RELEASE}-migrate"
    kp logs "job/${K8S_PROD_RELEASE}-migrate" --tail=8 2>&1 | sed 's/^/      job: /'
  else
    installed=1
  fi
  if [[ "$installed" -eq 1 ]]; then
    if ! kp rollout status "deploy/$K8S_PROD_RELEASE" --timeout=240s >/dev/null 2>&1; then
      probe_fail "a rolled-out Deployment under production" "$(k8s_prod_newest_log | tail -6)" \
        "the server names every open gap and every preparation refusal on its way out"
    else
      report="$(kp exec "deploy/$K8S_PROD_RELEASE" -c ferroehr -- /usr/local/bin/ferroehr report --output - 2>/dev/null)"
      gaps="$(jq -r '.deployment.gaps | join(" ")' <<<"$report" 2>/dev/null)"
      accepted="$(jq -r '.deployment.accepted | join(" ")' <<<"$report" 2>/dev/null)"
      assert_eq "production" "$(jq -r '.deployment.profile' <<<"$report" 2>/dev/null)" \
        "ferroehr report inside the running pod, over its live pools"
      assert_eq "plaintext_listener withdrawals_not_kept" "$gaps" \
        "the measured gaps over three clusters: shared_cluster must not be among them"
      assert_eq "plaintext_listener withdrawals_not_kept" "$accepted" \
        "of the gaps accepted by name, exactly these two are open here"
    fi
  fi
  probe_done

  probe "P-K8S-PROD-TLS" "working" "server" "#3788" \
    "the migration Job and the server reach all three clusters with sslmode=verify-full, the certificates checked against the CA the overlay mounts at /etc/ferroehr-db-ca"
  if [[ "$installed" -eq 0 ]]; then
    probe_fail "an installed release" "the install failed above"
  elif [[ -z "${report:-}" ]]; then
    probe_fail "a booted server that read its live pools" "the rollout never completed"
  else
    assert_eq "/etc/ferroehr-db-ca" \
      "$(kp get deploy "$K8S_PROD_RELEASE" -o jsonpath='{.spec.template.spec.containers[0].volumeMounts[?(@.name=="db-ca")].mountPath}')" \
      "the overlay mounts the CA where every DSN's sslrootcert names it"
    local ssl_rows
    ssl_rows="$(for domain in "${K8S_PROD_DOMAINS[@]}"; do
      k8s_prod_psql "$domain" "SELECT count(*) FROM pg_stat_ssl s JOIN pg_stat_activity a USING (pid) WHERE a.usename = '$(k8s_prod_login "$domain")' AND NOT s.ssl"
    done | sort -u | tr '\n' ' ')"
    assert_eq "0 " "$ssl_rows" \
      "no domain role holds a connection without TLS on its cluster"
  fi
  probe_done
  k8s_record_host_users "$K8S_PROD_NS" "$K8S_PROD_RELEASE"

  probe "P-K8S-PROD-VERIFIER" "broken" "chart" "#8391" \
    "the serving pod holds no credential that can change a schema: it verified on a login that only reads which migrations ran"
  if [[ "$installed" -eq 0 ]]; then
    probe_fail "an installed release" "the install failed above"
  else
    local mounted
    mounted="$(kp get deploy "$K8S_PROD_RELEASE" -o json \
      | jq -r '[.spec.template.spec.volumes[].projected.sources[]?.secret.name // empty] | join(" ")')"
    assert_contains "$mounted" "probe-db-party-verify" "the pod mounts the verifier of the party cluster"
    assert_not_contains "$mounted" "-migrate" "no migrator's Secret reaches the serving pod"
    for domain in "${K8S_PROD_DOMAINS[@]}"; do
      assert_eq "f f" "$(k8s_prod_psql "$domain" "SELECT concat_ws(' ', has_schema_privilege('probe_verifier', '$domain', 'CREATE'), has_table_privilege('probe_verifier', '$domain._sqlx_migrations', 'INSERT,UPDATE,DELETE'))")" \
        "the verifier changes nothing on the $domain cluster"
    done
  fi
  probe_done

  probe "P-K8S-PROD-SHARED" "broken" "server" "#3692" \
    "with all three domains on one cluster, each on its own role, the production boot refuses and names shared_cluster"
  if [[ "$installed" -eq 0 ]]; then
    probe_fail "an installed release to re-point" "the install failed above"
    probe_done
    return 0
  fi
  # Re-pointed at the clinical cluster, the upgrade's Job prepares every set
  # there, so the boot reaches the posture check instead of stopping at verify.
  k8s_prod_secrets shared
  if ! helm upgrade "${helm_args[@]}" --set usageReport.enabled=false --set ferropix.usageReport.enabled=false --timeout 6m >"$PROBE_TMP/prod-helm-shared.log" 2>&1; then
    probe_fail "the upgrade's migration Job prepared the shared cluster" \
      "$(tail -4 "$PROBE_TMP/prod-helm-shared.log")"
    probe_done
    return 0
  fi
  kp rollout restart "deploy/$K8S_PROD_RELEASE" >/dev/null 2>&1
  local log="" _i
  for _i in $(seq 1 45); do
    log="$(k8s_prod_newest_log)"
    case "$log" in *shared_cluster*) break ;; *) ;; esac
    sleep 4
  done
  assert_contains "$log" "shared_cluster" \
    "two pools on one cluster must refuse the production boot by name"
  assert_not_contains "$log" "shared_credential" \
    "the domains still connect on three login roles; only the cluster is shared"
  if kp rollout status "deploy/$K8S_PROD_RELEASE" --timeout=30s >/dev/null 2>&1; then
    probe_fail "the restarted Deployment never becomes ready" "the rollout completed"
  fi
  probe_done

  # The form the chart's defaults ask for, on a store that ran on one login: the
  # tool of the database image hands the schemas to the migrator and drops the
  # old login, and the four Secrets then name the four logins.
  probe "P-K8S-PROD-LOGINS" "working" "chart" "#8373" \
    "a store that one login made moves to the four logins, and the release serves it on one cluster with the serving logins unable to change a schema or reach the other domain"
  local separated=0
  if ! k8s_prod_separate; then
    probe_fail "ferroehr-db-logins on the clinical cluster" "$(tail -3 "$PROBE_TMP/prod-logins.log")"
    probe_done
    return 0
  fi
  k8s_prod_secrets separated
  if ! helm upgrade "${helm_args[@]}" --set usageReport.enabled=false --set ferropix.usageReport.enabled=false \
    --set 'config.deployment.accepts={plaintext_listener,merges_not_followed,withdrawals_not_kept,shared_cluster}' \
    --timeout 6m >"$PROBE_TMP/prod-helm-logins.log" 2>&1; then
    probe_fail "the upgrade's migration Job ran as ferroehr_migrator" "$(tail -4 "$PROBE_TMP/prod-helm-logins.log")"
  elif ! kp rollout status "deploy/$K8S_PROD_RELEASE" --timeout=240s >/dev/null 2>&1; then
    probe_fail "a rolled-out Deployment on the four logins" "$(k8s_prod_newest_log | tail -6)"
  else
    assert_eq "shared_cluster plaintext_listener withdrawals_not_kept" \
      "$(kp exec "deploy/$K8S_PROD_RELEASE" -c ferroehr -- /usr/local/bin/ferroehr report --output - 2>/dev/null \
        | jq -r '.deployment.gaps | join(" ")' 2>/dev/null)" \
      "neither shared_credential nor migrate_on_runtime_credential is open"
    local login statement said
    while IFS='|' read -r login statement; do
      said="$(docker compose -p "$(k8s_prod_project clinical)" exec -T ferroehr-postgres \
        psql -U "$login" -d "${PG_INIT_DB:-ferroehr}" -tAc "$statement" 2>&1 </dev/null)"
      case "$said" in
        *"must be owner of"* | *"permission denied"*) ;;
        *) probe_fail "PostgreSQL refuses $login: $statement" "$said" ;;
      esac
    done <<'SQL'
ferroehr_clinical|ALTER TABLE clinical.ehr ADD COLUMN probe integer
ferroehr_clinical|ALTER TABLE audit.audit_search_set DISABLE TRIGGER ALL
ferroehr_clinical|SELECT count(*) FROM party.vo_head
ferroehr_party|ALTER TABLE party.vo_head ADD COLUMN probe integer
ferroehr_party|SELECT count(*) FROM clinical.ehr
ferroehr_verifier|SELECT count(*) FROM clinical.ehr
ferroehr_verifier|DELETE FROM clinical._sqlx_migrations
SQL
    separated=1
  fi
  probe_done
  if [[ "$separated" -eq 1 ]]; then
    probes_k8s_recovery "${helm_args[@]}"
  else
    uncovered "P-K8S-PROD-JOURNAL" "the release on the four logins it starts from does not stand"
  fi
}

# --render-check: the production install above, rendered rather than installed.
# It proves the probe's overrides and the overlay agree on every credential the
# render consumes, so a renamed Secret or key fails here and not on a cluster.
render_check() {
  command -v helm >/dev/null || { red "helm not found on PATH"; exit 1; }
  PROBE_K8S_IMAGE_REPO="ghcr.io/ferrohealth/ferroehr"
  PROBE_K8S_IMAGE_TAG="render-check"
  k8s_prod_overrides
  local -a helm_args=()
  local line
  while IFS= read -r line; do helm_args+=("$line"); done < <(k8s_prod_helm_args)
  local rendered failed=0 want
  if ! rendered="$(helm template "${helm_args[@]}" 2>&1)"; then
    red "the production install does not render:"
    printf '%s\n' "$rendered" | sed -n 1,8p
    exit 1
  fi
  for want in \
    'profile = "production"' \
    'accepts = ["plaintext_listener", "merges_not_followed", "withdrawals_not_kept"]' \
    'migrations = "verify"' \
    "name: probe-db-migrate" \
    "name: probe-db-clinical" \
    "name: probe-db-party" \
    "name: probe-db-audit" \
    "name: probe-db-party-migrate" \
    "name: probe-db-audit-migrate" \
    "name: probe-db-clinical-verify" \
    "name: probe-db-party-verify" \
    "name: probe-db-audit-verify" \
    'value: "/etc/ferroehr-secrets/storage.party.url"' \
    'value: "/etc/ferroehr-secrets/storage.audit.url"' \
    'value: "/etc/ferroehr-secrets/db.migrate_url"' \
    'value: "/etc/ferroehr-secrets/storage.migrate.party.url"' \
    'value: "/etc/ferroehr-secrets/storage.migrate.audit.url"' \
    "name: ${K8S_PROD_RELEASE}-migrate" \
    "name: ${K8S_PROD_CA_CONFIGMAP}" \
    "mountPath: /etc/ferroehr-db-ca" \
    'jwks_file = "/etc/ferroehr/probe-jwks.json"'; do
    grep -qF -- "$want" <<<"$rendered" || { red "  the production install render lacks: ${want}"; failed=1; }
  done
  grep -qF 'subject_index = "local"' <<<"$rendered" || { red "  the production install render does not run the in-instance EHR index"; failed=1; }
  if grep -qF 'ferroehr-pix-client' <<<"$rendered"; then
    red "  the production install render still reads the PIXm client Secret, which no probe Secret backs"
    failed=1
  fi
  if grep -qE 'name: [a-z0-9-]*ferropix' <<<"$rendered"; then
    red "  the production install render still deploys FerroPIX, which no probe Secret backs"
    failed=1
  fi
  [[ "$(grep -c -- '- key: dsn' <<<"$rendered")" -ge 9 ]] \
    || { red "  fewer than nine projections read the probe's 'dsn' key (the Deployment: three domains and the three it verifies with; the Job: the migrator and two domain migrators)"; failed=1; }
  [[ "$failed" -eq 0 ]] || exit 1
  green "render-check: the production install wires three domain DSNs, three verifiers and the migrators of the Job to the probe's Secrets"
}

if [[ "$RENDER_CHECK" -eq 1 ]]; then
  render_check
  rm -rf "$PROBE_TMP"
  exit 0
fi

cleanup() {
  if [[ "$KEEP_UP" -eq 0 ]]; then
    k8s_prod_teardown
    k8s_teardown
    k8s_backup_teardown
  else
    k8s_pf_stop
    k8s_term_pf_stop
    dim "── release left installed (--keep-up): kubectl -n $K8S_NS get pods"
  fi
  rm -rf "$PROBE_TMP"
}
trap cleanup EXIT

# A podman host has no `docker` CLI: kind runs its node as a podman container
# and compose runs through docker-compose against the podman machine's socket.
# The harness speaks `docker compose` and `docker exec`, so both are routed here
# and nothing changes where a real docker CLI exists.
if ! command -v docker >/dev/null 2>&1 && command -v podman >/dev/null 2>&1; then
  docker() {
    local subcommand="$1"
    if [[ "$subcommand" == compose ]]; then
      shift
      docker-compose "$@"
    else
      podman "$@"
    fi
  }
  if [[ -z "${DOCKER_HOST:-}" ]]; then
    DOCKER_HOST="unix://$(podman machine inspect --format '{{.ConnectionInfo.PodmanSocket.Path}}' 2>/dev/null)"
    export DOCKER_HOST
  fi
  command -v docker-compose >/dev/null || { red "docker-compose not found on PATH (podman host)"; exit 1; }
fi

for tool in kubectl helm docker jq; do
  command -v "$tool" >/dev/null || { red "$tool not found on PATH"; exit 1; }
done
# The FerroPIX dependency the chart declares, fetched into charts/ once, as CI
# does before it calls this script: without it every render is refused.
chart_deps="$(helm dependency list deploy/helm/ferroehr 2>/dev/null)"
if grep -q 'missing' <<<"$chart_deps"; then
  helm dependency build deploy/helm/ferroehr >/dev/null || { red "helm dependency build failed"; exit 1; }
fi
kubectl cluster-info >/dev/null 2>&1 || {
  red "no reachable cluster — this harness needs one (Docker Desktop Kubernetes is enough)"
  exit 1
}

# Which image to probe. A locally built one is a legitimate SUT for behaviour
# and hardening; it is NOT legitimate for a provenance claim, since it carries
# no attestation — nothing here makes one.
if [[ -n "${PROBE_K8S_IMAGE:-}" ]]; then
  PROBE_K8S_IMAGE_REPO="${PROBE_K8S_IMAGE%:*}"
  PROBE_K8S_IMAGE_TAG="${PROBE_K8S_IMAGE##*:}"
else
  PROBE_K8S_IMAGE_REPO="ghcr.io/ferrohealth/ferroehr"
  # Detection goes through the cluster's node name, not `docker ps` — Docker
  # Desktop hides its node from the container list while `docker exec` into it
  # works, so a ps-based check reports "no node" on the commonest dev cluster.
  node="$(k8s_node_container || true)"
  if [[ -n "$node" ]] && [[ "$(docker exec "$node" crictl images 2>/dev/null \
       | grep -cE 'ferrohealth/ferroehr +dev-local')" != "0" ]]; then
    PROBE_K8S_IMAGE_TAG="dev-local"
  else
    PROBE_K8S_IMAGE_TAG="$(grep '^appVersion:' deploy/helm/ferroehr/Chart.yaml | awk '{print $2}' | tr -d '"')"
  fi
fi

bold "── deployment probes: kubernetes ───────────────────────────"
echo "  context:   $(kubectl config current-context)"
echo "  node:      $(kubectl get nodes -o jsonpath='{.items[0].status.nodeInfo.kubeletVersion}' 2>/dev/null)"
echo "  image:     $PROBE_K8S_IMAGE_REPO:$PROBE_K8S_IMAGE_TAG"
echo "  namespace: $K8S_NS"
if [[ -n "${PROBE_K8S_VALUES:-}" ]]; then
  echo "  overrides: $PROBE_K8S_VALUES (not the chart's defaults)"
fi
echo

if [[ "$PRODUCTION_ONLY" -eq 1 ]]; then
  bold "bringing up the three host databases the production probes point at"
  k8s_prod_db_up || { red "FATAL: the three compose PostgreSQL clusters never became ready"; exit 1; }
  K8S_DB_PORT="$(k8s_prod_port clinical)"
else
  bold "bringing up the host database the chart will be pointed at"
  k8s_db_up || { red "FATAL: the compose PostgreSQL never became ready"; exit 1; }
fi
K8S_DB_HOST="${PROBE_K8S_DB_HOST:-$(k8s_resolve_db_host)}"
if [[ -z "$K8S_DB_HOST" ]]; then
  red "FATAL: no address reached the host database from inside a pod"
  echo "  tried host.docker.internal, gateway.docker.internal and the node's default gateway"
  exit 1
fi
echo "  pods reach the database at $K8S_DB_HOST:$K8S_DB_PORT"

if [[ "$PRODUCTION_ONLY" -eq 1 ]]; then
  probes_k8s_production
  probe_report "$PROBE_OUT" "$PROBE_FAMILY"
  exit $?
fi

k8s_db_tls || { red "FATAL: the host database could not be certified for $K8S_DB_HOST"; exit 1; }
k8s_namespace
if [[ "$BRIDGE_ONLY" -eq 1 ]]; then
  if probes_k8s_boot; then
    probes_k8s_bridge
  else
    uncovered "every bridge probe" "the release did not come up, so the bridge had no CDR to reach"
  fi
  probe_report "$PROBE_OUT" "$PROBE_FAMILY"
  exit $?
fi
if [[ "$LIFECYCLE_ONLY" -eq 1 ]]; then
  if probes_k8s_boot; then
    probes_k8s_lifecycle
  else
    uncovered "every lifecycle probe" "the release did not come up, so there was nothing to restart or upgrade"
  fi
  probe_report "$PROBE_OUT" "$PROBE_FAMILY"
  exit $?
fi
if [[ "$BACKUP_ONLY" -eq 1 ]]; then
  if probes_k8s_boot; then
    probes_k8s_backup
  else
    uncovered "every backup probe" "the release did not come up, so it held no record to back up"
  fi
  probe_report "$PROBE_OUT" "$PROBE_FAMILY"
  exit $?
fi
if [[ "$EHR_INDEX_ONLY" -eq 1 ]]; then
  if probes_k8s_boot; then
    probes_k8s_ehr_index
  else
    uncovered "every EHR-index probe" "the release did not come up, so no mode could be installed over it"
  fi
  probe_report "$PROBE_OUT" "$PROBE_FAMILY"
  exit $?
fi
if [[ "$POSTURE_ONLY" -eq 1 ]]; then
  if probes_k8s_boot; then
    k8s_record_host_users "$K8S_NS" "$K8S_RELEASE"
    probes_k8s_runtime_posture
    probes_k8s_psa
    probes_k8s_service_links
    probes_k8s_secrets
    probes_k8s_readiness
    probes_k8s_viewer
    probes_k8s_terminology
    probes_k8s_original_state
  else
    uncovered "every posture probe" "the release did not come up, so no posture could be observed"
  fi
  probe_report "$PROBE_OUT" "$PROBE_FAMILY"
  exit $?
fi
if probes_k8s_boot; then
  # First: P-K8S-LIFE-MIGRATE-ONCE reads the pods of the install that met the
  # empty database.
  probes_k8s_lifecycle
  probes_k8s_backup
  k8s_record_host_users "$K8S_NS" "$K8S_RELEASE"
  probes_k8s_runtime_posture
  probes_k8s_psa
  probes_k8s_service_links
  probes_k8s_secrets
  probes_k8s_readiness
  probes_k8s_viewer
  probes_k8s_terminology
  probes_k8s_bridge
  probes_k8s_ehr_index
  # Last: it uninstalls the release and drops the database, which is the
  # procedure under test.
  probes_k8s_original_state
else
  red "the release never served — the probes that need a running CDR were not run"
  uncovered "every probe after P-K8S-SERVE" \
    "the release did not come up, so nothing downstream could be observed"
fi
# Its own namespace and its own three clusters, so it runs whatever the release
# above did.
probes_k8s_production

# ── The honest half ───────────────────────────────────────────────────────────
uncovered "NetworkPolicy enforcement, for the server policy and for the viewer policy this run installs narrowed" \
  "whether a policy is enforced is a property of the CNI, so this run proves the narrowed viewer recipe installs and still serves the peer it names, never that a peer outside ingressFrom is refused"
uncovered "load balancing across replicas" \
  "kube-proxy distributes connections, which needs conntrack on the node — readable only on a local-container node"
uncovered "horizontal autoscaling" \
  "the HPA needs a metrics API that a stock local cluster does not ship"
uncovered "Ingress and TLS termination, for the API and for the viewer" \
  "no controller is installed by this harness; both Ingress objects the chart renders are never reached"

probe_report "$PROBE_OUT" "$PROBE_FAMILY"

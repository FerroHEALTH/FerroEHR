# shellcheck shell=bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# Sourced by scripts/deploy-probe-k8s.sh: the production release keeps a journal
# of withdrawals on a claim of its own, its database is lost and restored, and
# the recovery pod of the page puts in force again what was withdrawn since
# (#8361). The commands are read from website/book/src/installation/kubernetes.md.
# No openEHR spec governs a restore: our own design.

K8S_RECOVERY_PAGE="website/book/src/installation/kubernetes.md"
K8S_RECOVERY_EHR="5a0d3c1e-8361-4000-8000-000000000001"

# k8s_recovery_scale <replicas>: scales the server and waits until that stands.
k8s_recovery_scale() {
  local replicas="$1"
  kp scale "deploy/$K8S_PROD_RELEASE" --replicas="$replicas" >/dev/null || return 1
  if [[ "$replicas" -eq 0 ]]; then
    kp wait --for=delete pod --timeout=120s \
      -l "app.kubernetes.io/name=ferroehr,app.kubernetes.io/instance=${K8S_PROD_RELEASE}" >/dev/null 2>&1
  else
    kp rollout status "deploy/$K8S_PROD_RELEASE" --timeout=180s >/dev/null 2>&1
  fi
}

# k8s_recovery_sql <database> <sql>: SQL on the clinical cluster, on any database.
k8s_recovery_sql() {
  docker compose -p "$(k8s_prod_project clinical)" exec -T ferroehr-postgres \
    psql -v ON_ERROR_STOP=1 -U postgres -d "$1" -tAc "$2"
}

# The function of the page, in the namespace of the probe.
k8s_recovery_function() {
  sed -n '/^recovery() {$/,/^}$/p' "$K8S_RECOVERY_PAGE" | sed "s/kubectl -n ferroehr /kubectl -n $K8S_PROD_NS /"
}

# Installs the release with a journal on a claim that one node mounts.
k8s_recovery_install() {
  kp create secret generic probe-journal-key --from-literal=journal-key="$(openssl rand -base64 32)" >/dev/null || return 1
  kp apply -f - >/dev/null <<'YAML' || return 1
apiVersion: v1
kind: PersistentVolumeClaim
metadata:
  name: probe-journal
spec:
  accessModes: [ReadWriteOnce]
  resources: {requests: {storage: 64Mi}}
YAML
  helm upgrade "$@" --set usageReport.enabled=false --set ferropix.usageReport.enabled=false \
    --set 'config.deployment.accepts={plaintext_listener,merges_not_followed,shared_cluster}' \
    --set recovery.journalExistingClaim=probe-journal --set recovery.keyExistingSecret=probe-journal-key \
    --set config.recovery.keep_days=30 --set replicaCount=1 --set autoscaling.enabled=false \
    --set strategy.type=Recreate --set strategy.rollingUpdate=null --timeout 6m
}

# k8s_recovery_journalled: waits until every act is in the journal.
k8s_recovery_journalled() {
  local db="$1" _i
  for _i in $(seq 1 30); do
    [[ "$(k8s_recovery_sql "$db" "SELECT (SELECT count(*) FROM clinical.withdrawal WHERE waits) + (SELECT count(*) FROM clinical.withdrawal_note)")" == 0 ]] && return 0
    sleep 1
  done
  return 1
}

# probes_k8s_recovery <helm argument>...: the release stands on the four logins.
probes_k8s_recovery() {
  local db="${PG_INIT_DB:-ferroehr}" log="$PROBE_TMP/recovery.log" said digest
  probe "P-K8S-PROD-JOURNAL" "working" "server" "#8361" \
    "a restored database is refused until the recovery pod of the page has put in force what was withdrawn after the backup"
  if ! k8s_recovery_install "$@" >"$log" 2>&1; then
    probe_fail "the release installs with a journal on a claim of its own" "$(tail -4 "$log")"
    probe_done
    return 0
  fi
  # The database of the release may hold records, so its journal begins on a word.
  k8s_recovery_scale 0
  # shellcheck disable=SC1090 # the function of the page
  source <(k8s_recovery_function)
  recovery accept-gap --apply --operator probe >"$log" 2>&1
  assert_contains "$(cat "$log")" "exit 0" "the journal begins"
  k8s_recovery_scale 1
  if ! kp rollout status "deploy/$K8S_PROD_RELEASE" --timeout=240s >/dev/null 2>&1; then
    probe_fail "a rolled-out Deployment that writes the journal" "$(k8s_prod_newest_log | tail -6)"
    probe_done
    return 0
  fi

  # The backup is a copy of the database, which nobody may use meanwhile.
  k8s_recovery_sql "$db" "INSERT INTO clinical.ehr (id, system_id) VALUES ('$K8S_RECOVERY_EHR', 'probe')" >/dev/null
  k8s_recovery_scale 0
  k8s_recovery_sql postgres "CREATE DATABASE probe_backup TEMPLATE \"$db\" OWNER ferroehr_migrator" >"$log" 2>&1 \
    || probe_fail "a backup of the database" "$(tail -3 "$log")"
  k8s_recovery_scale 1
  k8s_recovery_sql "$db" "UPDATE clinical.ehr SET research_objected_at = now() WHERE id = '$K8S_RECOVERY_EHR'" >/dev/null
  k8s_recovery_journalled "$db" || probe_fail "the act is in the journal" "it still waits after 30 seconds"
  k8s_recovery_scale 0
  { k8s_recovery_sql postgres "DROP DATABASE \"$db\" WITH (FORCE)" \
    && k8s_recovery_sql postgres "ALTER DATABASE probe_backup RENAME TO \"$db\""; } >"$log" 2>&1 \
    || probe_fail "the backup in the place of the lost database" "$(tail -3 "$log")"

  if k8s_recovery_scale 1; then
    probe_fail "the server refuses the restored database" "the rollout completed"
  fi
  said="$(k8s_prod_newest_log)"
  assert_contains "$said" "this database was restored" "the pod says why it does not start"
  k8s_recovery_scale 0

  recovery replay --journal --operator probe >"$log" 2>&1
  digest="$(sed -n 's/.*"digest": *"\([0-9a-f]*\)".*/\1/p' "$log" | tail -1)"
  assert_contains "$(cat "$log")" '"ehr"' "the plan counts the record"
  if grep -qF "$K8S_RECOVERY_EHR" "$log"; then
    probe_fail "a pod log without the id of a record" "the plan names it"
  fi
  recovery replay --journal --operator probe --apply "$digest" >"$log" 2>&1
  assert_contains "$(cat "$log")" "exit 0" "the second pod puts everything in force and ends with 0"
  assert_eq "t" "$(k8s_recovery_sql "$db" "SELECT research_objected_at IS NOT NULL FROM clinical.ehr WHERE id = '$K8S_RECOVERY_EHR'")" \
    "the objection made after the backup is in force again"
  k8s_recovery_scale 1 || probe_fail "the server starts after the replay" "$(k8s_prod_newest_log | tail -6)"
  probe_done
}

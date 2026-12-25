#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The backup family of the Kubernetes probe (#8370): the chart's own backup
# jobs make the dumps, and a restore from them serves the records.
#
# The commands are the blocks of the book's Kubernetes page, run as they stand
# (scripts/checks/readme-quickstart.sh holds each to a `follow` line here), so
# `kubectl` and `psql` below stand in for the reader's own. The restore goes
# into a second, empty PostgreSQL cluster: a dump also carries the grants to
# the backup roles, and the first cluster has those roles already.
#
# Sourced by scripts/deploy-probe-k8s.sh after kubernetes.sh; never run
# directly. No openEHR specification governs a backup: our own design.

readonly CHART=website/book/src/installation/kubernetes-integrations.md

K8S_BACKUP_PROJECT="${COMPOSE_PROJECT}-restored"
K8S_BACKUP_PORT="${PROBE_K8S_RESTORED_DB_PORT:-15451}"
K8S_BACKUP_CA="$PROBE_TMP/restored-db-ca.crt"
# The postgres image under probe, empty for the chart's own default.
K8S_BACKUP_IMAGE="${PROBE_K8S_POSTGRES_IMAGE:-}"
FOLLOW_OUT=""
FOLLOW_RC=0

# follow PAGE NAME: runs the block NAME of PAGE in the probe's namespace. Its
# output is in FOLLOW_OUT and its exit status in FOLLOW_RC.
follow() {
  local commands
  commands="$(bash scripts/checks/readme-quickstart.sh --block "$1" "$2")"
  FOLLOW_OUT="$(
    set -e
    # shellcheck disable=SC2329 # the blocks call both
    kubectl() { command kubectl -n "$K8S_NS" "$@"; }
    # The first argument is the reader's DSN; here it names a compose project.
    # shellcheck disable=SC2329 # as above
    psql() {
      local project="$1"
      shift
      docker compose -p "$project" exec -T -u postgres ferroehr-postgres \
        psql --dbname="${PG_INIT_DB:-ferroehr}" "$@"
    }
    eval "$commands" 2>&1
  )"
  FOLLOW_RC=$?
}

# The DSN of `$1` with password `$2` on the database at port `$3`.
k8s_backup_dsn() {
  printf 'postgres://%s:%s@%s:%s/%s?%s' "$1" "$2" "$K8S_DB_HOST" "$3" "${PG_INIT_DB:-ferroehr}" "$K8S_DB_TLS_QUERY"
}

k8s_backup_secret() { # <name> <key> <dsn>
  kc create secret generic "$1" --from-literal="$2=$3" --dry-run=client -o yaml | kc apply -f - >/dev/null 2>&1
}

# What the backup role `$1` reads when it asks for `$2`.
k8s_backup_reads() {
  docker compose -p "$COMPOSE_PROJECT" exec -T -u postgres ferroehr-postgres \
    psql --dbname="${PG_INIT_DB:-ferroehr}" -qtA -c "SET ROLE $1" -c "SELECT count(*) >= 0 FROM $2" 2>&1
}

k8s_backup_teardown() {
  docker compose -p "$K8S_BACKUP_PROJECT" down -v --remove-orphans >/dev/null 2>&1 || true
}

probes_k8s_backup() {
  bold "the chart's backup jobs, and a restore from what they wrote"

  local ehr uid code
  code="$(curl -s -u "$K8S_BASIC" -o /dev/null -w "$K8S_HTTP_CODE" -X POST \
    -H 'Content-Type: application/xml' --data-binary "@$K8S_LIFE_TEMPLATE" "$K8S_API/definition/template/adl1.4")"
  ehr="$(curl -s -u "$K8S_BASIC" -X POST -D - -o /dev/null "$K8S_API/ehr" \
    | tr -d '\r' | awk -F/ 'tolower($1) ~ /^location/ { print $NF }')"
  uid="$(curl -s -u "$K8S_BASIC" -X POST -D - -o /dev/null -H 'Content-Type: application/json' \
    --data-binary "@$K8S_LIFE_COMPOSITION" "$K8S_API/ehr/$ehr/composition" \
    | tr -d '\r"' | awk 'tolower($1) == "etag:" { sub(/^W\//, "", $2); print $2 }')"
  if [[ -z "$ehr" || -z "$uid" ]]; then
    probe "P-K8S-BACKUP-JOBS" "$PROBE_WORKING" "chart" "#8370" "a record to back up"
    probe_fail "a stored COMPOSITION" "template $code, EHR '${ehr:-none}', COMPOSITION '${uid:-none}'"
    probe_done
    return 0
  fi

  # Throwaway passwords of the probe's own two databases, read by the blocks.
  # shellcheck disable=SC2034
  local CLINICAL_PASSWORD PARTY_PASSWORD DATABASE RESTORE_IMAGE
  CLINICAL_PASSWORD="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
  PARTY_PASSWORD="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"

  probe "P-K8S-BACKUP-JOBS" "$PROBE_WORKING" "chart" "#8370" \
    "each backup CronJob runs as a Job, under a read-only role of its own domain, and writes its dump to its own claim"
  DATABASE="$COMPOSE_PROJECT"
  follow "$CHART" backup-roles
  [[ "$FOLLOW_RC" -eq 0 ]] || probe_fail "the backup roles created" "$(tail -n 3 <<< "$FOLLOW_OUT")"
  follow "$CHART" backup-grants
  [[ "$FOLLOW_RC" -eq 0 ]] || probe_fail "the backup roles granted their domain" "$(tail -n 3 <<< "$FOLLOW_OUT")"
  k8s_backup_secret ferroehr-backup-clinical FERROEHR__DATABASE__URL \
    "$(k8s_backup_dsn ferroehr_backup_clinical "$CLINICAL_PASSWORD" "$K8S_DB_PORT")"
  k8s_backup_secret ferroehr-backup-party FERROEHR__DATABASE__PARTY__URL \
    "$(k8s_backup_dsn ferroehr_backup_party "$PARTY_PASSWORD" "$K8S_DB_PORT")"
  kc apply -f - >/dev/null 2>&1 <<'YAML'
apiVersion: v1
kind: PersistentVolumeClaim
metadata: { name: ferroehr-backup-clinical }
spec: { accessModes: [ReadWriteOnce], resources: { requests: { storage: 256Mi } } }
---
apiVersion: v1
kind: PersistentVolumeClaim
metadata: { name: ferroehr-backup-party }
spec: { accessModes: [ReadWriteOnce], resources: { requests: { storage: 256Mi } } }
YAML
  local -a backup=(--set backup.enabled=true
    --set backup.clinical.existingSecret=ferroehr-backup-clinical
    --set backup.clinical.persistentVolumeClaim=ferroehr-backup-clinical
    --set backup.party.existingSecret=ferroehr-backup-party
    --set backup.party.persistentVolumeClaim=ferroehr-backup-party)
  if [[ -n "$K8S_BACKUP_IMAGE" ]]; then
    backup+=(--set "backup.image.repository=${K8S_BACKUP_IMAGE%:*}" --set "backup.image.tag=${K8S_BACKUP_IMAGE##*:}")
  fi
  k8s_install "${backup[@]}" || probe_fail "a release with its backup jobs" "$K8S_HELM_REFUSED"
  follow "$CHART" backup-now
  if [[ "$FOLLOW_RC" -ne 0 ]]; then
    probe_fail "both backup jobs complete" \
      "$(kc logs job/backup-clinical-now 2>&1 | tail -n 3) / $(kc logs job/backup-party-now 2>&1 | tail -n 3)" \
      "$(tail -n 2 <<< "$FOLLOW_OUT")"
  fi
  probe_done

  probe "P-K8S-BACKUP-CREDENTIAL" "$PROBE_BROKEN" "database" "#8370" \
    "neither backup role reads the other domain"
  assert_eq "t" "$(k8s_backup_reads ferroehr_backup_clinical clinical.ehr)" "the clinical backup role reads its own domain"
  assert_eq "t" "$(k8s_backup_reads ferroehr_backup_party party.vo_head)" "the party backup role reads its own domain"
  assert_contains "$(k8s_backup_reads ferroehr_backup_clinical party.vo_head)" "permission denied" \
    "one credential that reads both domains re-joins what two dumps keep apart"
  assert_contains "$(k8s_backup_reads ferroehr_backup_party clinical.ehr)" "permission denied" \
    "one credential that reads both domains re-joins what two dumps keep apart"
  probe_done

  probe "P-K8S-BACKUP-RESTORE" "$PROBE_WORKING" "database" "#8370" \
    "the dumps restore into an empty database of another cluster"
  if ! FERROEHR_BIND_HOST=0.0.0.0 FERROEHR_DB_PORT="$K8S_BACKUP_PORT" docker compose -p "$K8S_BACKUP_PROJECT" \
      -f docker-compose.yml -f docker-compose.db-publish.yml up -d ferroehr-postgres >/dev/null 2>&1 \
    || ! k8s_pg_ready "$K8S_BACKUP_PROJECT" || ! k8s_db_certify "$K8S_BACKUP_PROJECT" "$K8S_BACKUP_CA"; then
    probe_fail "a second PostgreSQL cluster" "it never became ready"
    probe_done
    return 0
  fi
  kc create configmap ferroehr-db-ca --from-file=ca.crt="$K8S_BACKUP_CA" --dry-run=client -o yaml \
    | kc apply -f - >/dev/null 2>&1
  k8s_backup_secret ferroehr-db-restored FERROEHR__DATABASE__URL \
    "$(k8s_backup_dsn "${PG_INIT_USER:-ferroehr}" "${PG_INIT_PASSWORD:-ferroehr}" "$K8S_BACKUP_PORT")"
  # shellcheck disable=SC2034 # the blocks read it
  DATABASE="$K8S_BACKUP_PROJECT"
  # shellcheck disable=SC2034 # as above
  RESTORE_IMAGE="${K8S_BACKUP_IMAGE:-ghcr.io/ferrohealth/ferroehr-postgres:$PROBE_K8S_IMAGE_TAG}"
  follow "$CHART" backup-roles
  [[ "$FOLLOW_RC" -eq 0 ]] || probe_fail "the backup roles in the new cluster" "$(tail -n 3 <<< "$FOLLOW_OUT")"
  follow "$CHART" restore-job
  if [[ "$FOLLOW_RC" -ne 0 ]]; then
    probe_fail "the restore job complete" "$(kc logs job/ferroehr-restore 2>&1 | tail -n 4)" "$(tail -n 2 <<< "$FOLLOW_OUT")"
  fi
  probe_done

  probe "P-K8S-BACKUP-SERVES" "$PROBE_WORKING" "server" "#8370" \
    "the release starts on the restored database, db verify passes, and the record reads back"
  if ! k8s_install "${backup[@]}" --set database.existingSecret=ferroehr-db-restored \
      --set database.caConfigMap=ferroehr-db-ca; then
    probe_fail "the release pointed at the restored database" "$K8S_HELM_REFUSED"
  elif ! k8s_rollout 300s; then
    probe_fail "the server started on the restored database" \
      "$(kc logs -l app.kubernetes.io/name=ferroehr --tail=3 2>&1 | tail -n 3)"
  else
    local verify
    # The first database is gone, so an answer can only come from the second.
    k8s_db_stop
    k8s_life_reforward
    verify="$(k8s_life_verify)" || probe_fail "ferroehr db verify exiting 0" "${verify:0:300}"
    assert_eq "200" "$(http_code -u "$K8S_BASIC" "$K8S_API/ehr/$ehr")" "the EHR reads back"
    assert_eq "200" "$(http_code -u "$K8S_BASIC" "$K8S_API/ehr/$ehr/composition/$uid")" \
      "the COMPOSITION stored before the dump reads back"
  fi
  probe_done
  # Back to the first database and the shipped values for the families that follow.
  k8s_db_start
  k8s_pg_ready "$COMPOSE_PROJECT"
  k8s_install
  k8s_rollout 300s
  k8s_life_reforward
}

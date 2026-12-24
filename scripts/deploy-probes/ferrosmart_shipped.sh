#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The FerroSMART overlays as they ship (#8151).
#
# The hospital scenario runs the overlays with a FerroSMART configuration,
# clients and people of its own, so it says nothing about what the files hold.
# This family starts them as the book does ("Behind FerroSMART",
# website/book/src/installation/compose.md), adds nothing, and signs the demo
# person `clinician` in to the viewer.
#
# Sourced by scripts/deploy-probe.sh after hospital.sh, whose sign-in it uses;
# never run directly. No specification governs the driver: our own design.

# The stack as the book's command starts it.
fs_dc() {
  dc -f docker-compose.yml -f docker-compose.ferrosmart.yml \
    -f "docker-compose.ferrosmart-$HS_UPSTREAM.yml" --profile viewer "$@"
}

# The secrets the overlays ask for, made as their headers say.
fs_secrets() {
  bash docker/ferrosmart/secrets.sh "$HS_DIR" >/dev/null || return 1
  [[ "$HS_UPSTREAM" = zitadel ]] || return 0
  openssl rand -hex 16 | tr -d '\n' > "$HS_DIR/zitadel_masterkey"
  printf '%s' "$HS_PASSWORD" > "$HS_DIR/zitadel_user_password"
  mkdir -p "$HS_DIR/zitadel"
  chmod 0644 "$HS_DIR/zitadel_masterkey" "$HS_DIR/zitadel_user_password"
}

# The demo person opens the patient list and a record in the viewer.
probes_ferrosmart_shipped() {
  local ehr listing
  bold "The FerroSMART overlays as they ship, $HS_UPSTREAM upstream (#8151)"
  probe "P-FERROSMART-SHIPPED" "$PROBE_WORKING" "deployment" "#8151" \
    "the demo person of the overlays signs in to the viewer and finds a patient in the list"
  # The realm import gives the password; ZITADEL's comes from the secrets.
  HS_PASSWORD=clinician
  [[ "$HS_UPSTREAM" = zitadel ]] && HS_PASSWORD="A1!$(openssl rand -hex 12)"
  HS_DIR="$PROBE_TMP/ferrosmart-shipped"
  mkdir -p "$HS_DIR"
  unset FERROSMART_CONFIG_FILE FERROSMART_CLIENTS_DIR FERROSMART_SUBJECT_NAMESPACE FERROEHR_EHR_INDEX
  export FERROSMART_SECRETS="$HS_DIR" FERROSMART_ZITADEL_DIR="$HS_DIR/zitadel"
  export FERROSMART_ZITADEL_UID
  FERROSMART_ZITADEL_UID="$(id -u):$(id -g)"
  FERROEHR_VIEWER_APP_KEY="$(openssl rand -base64 32)"
  export FERROEHR_VIEWER_APP_KEY
  fs_dc down -v --remove-orphans >/dev/null 2>&1 || true
  if ! fs_secrets || ! fs_dc up -d --wait >"$PROBE_TMP/ferrosmart-shipped.up" 2>&1; then
    probe_fail "the book's command starts the stack" "$(tail -3 "$PROBE_TMP/ferrosmart-shipped.up" 2>/dev/null | tr '\n' ' ')"
    fs_dc ps -a --format '      {{.Service}} {{.State}} {{.Status}}' 2>&1
  else
    h_call 1 admin POST /ehr
    ehr="$(jq -r '.ehr_id.value // empty' <<<"$H_BODY")"
    assert_eq "201 yes" "$H_CODE $([[ -n "$ehr" ]] && echo yes || echo no)" "the quickstart user creates an EHR"
    if h_viewer_sign_in clinician; then
      h_viewer_page /patients
      # The CDR's status and the code of its refusal, never a row of the list.
      listing="$(h_viewer_prop '.props.patients.listing
        | if .state == "read" then "read \(.value.total)" else "\(.state) \(.failure | tostring)" end')"
      assert_eq "200 Patients read 1" "$H_CODE $(h_viewer_prop .component) $listing" "the patient list lists the EHR"
      h_viewer_page "/patients/$ehr"
      assert_eq "200 Record/Summary" "$H_CODE $(h_viewer_prop .component)" "the record opens"
      echo "      the patient list: $listing"
      h_viewer_leave
    else
      probe_fail "the demo person signed in to the viewer" "the sign-in stopped"
    fi
  fi
  probe_done
  fs_dc down -v --remove-orphans >/dev/null 2>&1 || true
  unset HS_DIR HS_PASSWORD FERROSMART_SECRETS FERROSMART_ZITADEL_DIR FERROSMART_ZITADEL_UID
}

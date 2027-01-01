#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The hospital's PIX merge and steward revert (#5693).
#
# FerroEHR subscribes to FerroPIX with PMIR ITI-94 and applies its ITI-93
# messages. A data steward merges a duplicate record of a patient in FerroPIX
# and later reverts the merge; each time the second record's EHR follows on
# both instances: after the merge Dr. Jansen reads it under the survivor's
# care relationship, after the revert she is refused again. Everything is
# observed over HTTP.
#
# A laboratory's result filed under another patient's number, and corrected later, puts a
# pseudonym in question: the record stays open with a notice until a steward answers (#8840).
# So do two patients a steward takes apart after they were one: after the answer their record
# opens for the patient it names alone, or for nobody.
#
# Sourced by scripts/deploy-probe.sh after hospital.sh, whose helpers it
# reuses; never run directly.

# FerroPIX on the hospital's stack, which every call reaches on loopback.
HP_PIX="http://localhost:${FERROEHR_PIX_PORT}"
# The source domain the quickstart's ADT system feeds.
HP_SOURCE="urn:oid:2.999.1.1"
# The clinical pseudonymisation domain.
HP_CLINICAL="urn:oid:2.999.7.1"
# The laboratory's domain with its Source, and an invented register whose number joins two records.
HP_LAB="urn:oid:2.999.1.2"
HP_LAB_CLIENT="laboratory-source"
HP_REGISTER="urn:oid:2.999.1.9"

# The FerroPIX release of the PMIR leg, pinned by digest: it authenticates its
# ITI-93 sender (FerroPIX #655), states every Patient's `active` and links
# (FerroPIX #656) and keeps each message until its subscriber takes it, which it
# states of the subscription (FerroPIX #1264).
HP_FERROPIX_IMAGE="ghcr.io/ferrohealth/ferropix:0.0.80@sha256:a3eb3bbd44b70f6ad59d1129d7b61c4f270dc71d649785865b482f465f710a13"

# Writes once per run, under `dir`, a test CA and the certificate both
# instances serve their listener with (`localhost`, `127.0.0.1`): ITI-93 needs
# secure transport (PMIR 1.6.0 §2:3.93.5), so the feed reaches FerroEHR over
# TLS the CA anchors. The CA publishes no revocation service, so FerroPIX
# trusts it through `trust_roots_without_revocation_file`.
hospital_pix_tls() {
  local dir="$1"
  [[ -s "$dir/ferroehr.crt" ]] && return 0
  mkdir -p "$dir"
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 2 \
    -subj "/CN=FerroEHR hospital probe CA" -addext basicConstraints=critical,CA:true \
    -keyout "$dir/ca.key" -out "$dir/ca.crt" 2>/dev/null
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=localhost" \
    -keyout "$dir/ferroehr.key" -out "$dir/ferroehr.csr" 2>/dev/null
  openssl x509 -req -in "$dir/ferroehr.csr" -CA "$dir/ca.crt" -CAkey "$dir/ca.key" \
    -CAcreateserial -days 2 -out "$dir/ferroehr.crt" \
    -extfile <(printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth\n') 2>/dev/null
  # FerroPIX's production profile reads every secret from a file: its feed
  # client's secret at the quickstart issuer, which signs any.
  printf 'quickstart' > "$dir/feed-secret"
  # NOTE: the containers run as a non-root user; the key is a throwaway of this run.
  chmod 0755 "$dir"
  chmod 0644 "$dir/ca.crt" "$dir/ferroehr.crt" "$dir/ferroehr.key" "$dir/feed-secret"
}

# The overlay of the PMIR leg, written to `out` with the TLS material under
# `dir`: both instances serve TLS under an https public base URL, subscribe
# with the quickstart client `ferroehr` and trust the feed of the client
# `ferropix`; FerroPIX runs on its production profile with PMIR, its operator
# API and the consumer entry that presents its IUA token to FerroEHR over TLS
# the test CA anchors.
hospital_pix_overlay() {
  local out="$1" dir="$2"
  cat > "$out" <<YAML
x-pix-env: &pix-env
  FERROEHR__SERVER__PUBLIC_BASE_URL: https://localhost:8080
  FERROEHR__SERVER__TLS__CERTIFICATE_FILE: /run/pmir-tls/ferroehr.crt
  FERROEHR__SERVER__TLS__KEY_FILE: /run/pmir-tls/ferroehr.key
  FERROEHR__PIX__FEED_ISSUER: http://localhost:8180/quickstart
  FERROEHR__PIX__FEED_CLIENT_ID: ferropix
  FERROEHR__PIX__ENDPOINT__URL: http://localhost:8090/fhir
  FERROEHR__PIX__ENDPOINT__CREDENTIALS__OAUTH__TOKEN_ENDPOINT: http://localhost:8180/quickstart/token
  FERROEHR__PIX__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_ID: ferroehr
  FERROEHR__PIX__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET: quickstart
  FERROEHR__PIX__ENDPOINT__CREDENTIALS__OAUTH__SCOPE: "system/Subscription.cruds system/Patient.rs"
services:
  ferroehr:
    environment: *pix-env
    volumes:
      - $dir:/run/pmir-tls:ro
  ferroehr-2:
    environment: *pix-env
    volumes:
      - $dir:/run/pmir-tls:ro
  ferropix:
    image: $HP_FERROPIX_IMAGE
    volumes:
      - $dir:/run/pmir-tls:ro
  # FerroSMART's patient picker reads the EHR over the TLS the test CA
  # anchors; its client reads the platform's trust store.
  ferrosmart:
    environment:
      SSL_CERT_FILE: /run/pmir-tls/ca.crt
    volumes:
      - $dir:/run/pmir-tls:ro
configs:
  ferropix-config:
    content: |
      profile = "production"
      public_base_url = "http://localhost:8090"

      [db]
      url_file = "/etc/ferropix/db-url"
      data_key_file = "/var/lib/ferropix-key/data-key"

      [auth.issuer.quickstart]
      issuer = "http://localhost:8180/quickstart"
      audience = ["http://localhost:8090/fhir"]

      [[trust.issuer]]
      issuer = "quickstart"
      clients = ["quickstart-source", "laboratory-source"]

      [[domain]]
      system = "urn:oid:2.999.1.1"
      name = "Quickstart hospital"
      kind = "local"
      identifier_type = "PI"
      source_client_id = "quickstart-source"

      [[domain]]
      system = "urn:oid:2.999.1.2"
      name = "Laboratory"
      kind = "local"
      identifier_type = "PI"
      source_client_id = "laboratory-source"

      [[domain]]
      system = "urn:oid:2.999.1.9"
      name = "Invented register"
      kind = "authoritative"
      identifier_type = "NI"
      source_client_id = "quickstart-source"

      [[pseudonym_domain]]
      namespace = "urn:oid:2.999.7.1"
      name = "FerroEHR clinical domain"
      consumer_client_ids = ["ferroehr"]
      subscriber_client_ids = ["ferroehr"]

      [operator]
      enabled = true

      [pmir]
      enabled = true

      [pmir.feed]
      max_attempts = 2

      [[pmir.feed.consumers]]
      url = "https://localhost:8080"

      [pmir.feed.consumers.tls]
      trust_roots_without_revocation_file = "/run/pmir-tls/ca.crt"

      [pmir.feed.consumers.credentials.oauth]
      token_endpoint = "http://localhost:8180/quickstart/token"
      client_id = "ferropix"
      client_secret_file = "/run/pmir-tls/feed-secret"
      scope = "ferroehr/pmir"

      [usage_report]
      deployment = "compose"
      state_dir = "/var/lib/ferropix"
YAML
  printf '%s' "$out"
}

# Restarts both instances and FerroPIX on the PMIR leg's overlay, over the
# stack hospital_up brought up: the provisioning one-shots ran over plain http
# before, and from here every call reaches the instances over TLS.
# shellcheck disable=SC2034 # H1 and H2 are read by h_base in hospital.sh
hospital_pix_up() {
  local dir="$PROBE_TMP/pmir-tls"
  hospital_pix_tls "$dir" || return 1
  HOSPITAL_FILES+=(-f "$(hospital_pix_overlay "$PROBE_TMP/hospital-pix.yml" "$dir")")
  export CURL_CA_BUNDLE="$dir/ca.crt"
  H1="https://localhost:${FERROEHR_PORT}"
  H2="https://localhost:${HOSPITAL_REPLICA_PORT}"
  if ! hdc up -d --wait --force-recreate --no-deps ferropix >/dev/null 2>&1; then
    printf '      log of ferropix:\n'
    hdc logs --no-color --tail 40 ferropix 2>&1 | sed 's/^/        /'
    return 1
  fi
  hdc up -d --wait --force-recreate --no-deps ferrosmart >/dev/null 2>&1 || return 1
  hospital_restart
}

# Puts the plain-http addresses back once the PMIR leg is done.
# shellcheck disable=SC2034 # H1 and H2 are read by h_base in hospital.sh
hospital_pix_down() {
  unset CURL_CA_BUNDLE
  HS_BASE="http://localhost:8080/ferroehr/rest/openehr/v1"
  H1="$CDR"
  H2="http://localhost:${HOSPITAL_REPLICA_PORT}"
}

# A client credentials token of the quickstart issuer for `client` with
# `scope`.
hp_token() {
  local client="$1" scope="$2"
  curl -s -H 'Host: localhost:8180' -d grant_type=client_credentials -d "client_id=$client" \
    -d client_secret=quickstart -d "scope=$scope" "$H_ISSUER_HTTP/quickstart/token" \
    | jq -r '.access_token // empty'
}

# Feeds the source record `mrn` to FerroPIX with the name `family`, `given`,
# as the hospital's ADT system does (IHE ITI-104).
hp_feed() {
  local mrn="$1" family="$2" given="$3"
  curl -s -o /dev/null -w '%{http_code}' -X PUT -H 'Host: localhost:8090' \
    -H "Authorization: Bearer $(hp_token quickstart-source system/Patient.cud)" \
    -H 'Content-Type: application/fhir+json' \
    "$HP_PIX/fhir/Patient?identifier=$HP_SOURCE%7C$mrn" \
    --data-binary "$(jq -nc --arg s "$HP_SOURCE" --arg m "$mrn" --arg f "$family" --arg g "$given" \
      '{resourceType:"Patient",identifier:[{system:$s,value:$m}],name:[{family:$f,given:[$g]}]}')"
}

# FerroPIX's person id of the source record `mrn`, read over PDQm (ITI-78).
hp_person() {
  local mrn="$1"
  curl -s -H 'Host: localhost:8090' -H "Authorization: Bearer $(hp_token ferroehr system/Patient.rs)" \
    -H 'Accept: application/fhir+json' \
    "$HP_PIX/fhir/Patient?identifier=$HP_SOURCE%7C$mrn" | jq -r '.entry[0].resource.id // empty'
}

# The pseudonym FerroPIX holds for `mrn` in the clinical domain (ITI-83).
hp_pseudonym() {
  local mrn="$1"
  curl -s -H 'Host: localhost:8090' -H "Authorization: Bearer $(hp_token ferroehr system/Patient.rs)" \
    -H 'Accept: application/fhir+json' \
    "$HP_PIX/fhir/Patient/\$ihe-pix?sourceIdentifier=$HP_SOURCE%7C$mrn&targetSystem=$HP_CLINICAL" \
    | jq -r --arg d "$HP_CLINICAL" '[.. | objects | select(.system? == $d) | .value] | first // empty'
}

# A steward call to FerroPIX's operator API: `method` `path` with `body`;
# sets PIX_CODE and PIX_BODY.
hp_steward() {
  local method="$1" path="$2" body="${3:-}" out
  out="$(curl -s -w '\n%{http_code}' -X "$method" -H 'Host: localhost:8090' \
    -H "Authorization: Bearer $(hp_token steward __ferropix.steward)" \
    -H 'Content-Type: application/json' ${body:+--data-binary "$body"} "$HP_PIX$path")"
  PIX_CODE="${out##*$'\n'}"
  PIX_BODY="${out%$'\n'*}"
}

# A patient PERSON of the patient template named `name`, carrying the source
# record `mrn` at the patient identifier path and declaring the clinical
# pseudonym `pseudonym` (#5648, #5634).
j_patient() {
  local name="$1" mrn="$2" pseudonym="$3" archetype="openEHR-DEMOGRAPHIC-PERSON.patient.v3"
  jq -nc --arg a "$archetype" --arg n "$name" --arg s "$HP_SOURCE" --arg m "$mrn" \
    --arg c "$HP_CLINICAL" --arg p "$pseudonym" --argjson k "$(j_term record_subject)" '
    def text(v): {_type:"DV_TEXT",value:v};
    {_type:"PERSON",archetype_node_id:$a,
     archetype_details:{_type:"ARCHETYPED",rm_version:"1.1.0",
       archetype_id:{_type:"ARCHETYPE_ID",value:$a},
       template_id:{_type:"TEMPLATE_ID",value:"openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0"}},
     name:text($n),
     details:{_type:"ITEM_TREE",archetype_node_id:"id2",name:text("Details"),items:[
       {_type:"ELEMENT",archetype_node_id:"id3",name:text("Patient identifier"),
        value:{_type:"DV_IDENTIFIER",issuer:$s,id:$m,type:"MR"}},
       {_type:"ELEMENT",archetype_node_id:"id36",name:$k,
        value:{_type:"DV_IDENTIFIER",issuer:$c,id:$p,type:"PI"}}]},
     identities:[{_type:"PARTY_IDENTITY",archetype_node_id:"id6",name:text("Legal name"),
       details:{_type:"ITEM_TREE",archetype_node_id:"id7",name:text("Name structure"),
         items:[{_type:"ELEMENT",archetype_node_id:"id8",name:text("Full name"),value:text($n)}]}}]}'
}

# An EHR on the clinical pseudonym `pseudonym`; its id in `hv ehr_<name>`.
hp_ehr() {
  local name="$1" pseudonym="$2"
  h_call 1 admin POST /ehr "$(jq -nc --arg p "$pseudonym" --arg c "$HP_CLINICAL" '{_type:"EHR_STATUS",
    archetype_node_id:"openEHR-EHR-EHR_STATUS.generic.v1",name:{_type:"DV_TEXT",value:"EHR status"},
    archetype_details:{_type:"ARCHETYPED",rm_version:"1.1.0",
      archetype_id:{_type:"ARCHETYPE_ID",value:"openEHR-EHR-EHR_STATUS.generic.v1"}},
    subject:{_type:"PARTY_SELF",external_ref:{_type:"PARTY_REF",namespace:$c,type:"PERSON",
      id:{_type:"HIER_OBJECT_ID",value:$p}}},is_queryable:true,is_modifiable:true}')"
  hv_set "ehr_$name" "$(jq -r '.ehr_id.value // empty' <<<"$H_BODY")"
  [[ "$H_CODE" = 201 ]]
}

# Reads the composition `comp` of `ehr` through instance `n` as `who` until it
# answers `expected`, at most 60 seconds: the feed is applied off the request
# path. Asserts the last answer.
hp_read_until() {
  local n="$1" who="$2" ehr="$3" comp="$4" expected="$5" what="$6" tries=0
  while (( tries < 30 )); do
    h_call "$n" "$who" GET "/ehr/$ehr/composition/$(hv "$comp")" "" TREAT
    [[ "$H_CODE" = "$expected" ]] && break
    tries=$((tries + 1))
    sleep 2
  done
  assert_eq "$expected" "$H_CODE" "$what"
}

# The other EHRs of the same person a lookup by the subject of `ehr` names to
# Dr. Jansen through instance `n` (#8330): `expected`, empty for none.
hp_other_ehrs() {
  local n="$1" ehr="$2" expected="$3" what="$4" subject
  h_call "$n" p:anna GET "/ehr/$ehr/ehr_status" "" TREAT
  subject="$(jq -r '.subject.external_ref | "subject_id=\(.id.value | @uri)&subject_namespace=\(.namespace | @uri)"' \
    <<<"$H_BODY")"
  h_call "$n" p:anna GET "/ehr?$subject" "" TREAT
  assert_eq "200 $expected" "$H_CODE $(grep -i '^link:.*rel="related"' <<<"$H_HEADERS" \
    | sed -E 's|.*/ehr/([0-9a-f-]+)>.*|\1|' | sort | paste -sd, -)" "$what"
}

# What both instances and FerroPIX logged of the subscription and the feed,
# for a probe the feed did not reach.
hp_feed_log() {
  local service
  for service in ferroehr ferroehr-2 ferropix; do
    printf '      %s on the PMIR feed:\n' "$service"
    hdc logs --no-color "$service" 2>&1 \
      | grep -iE 'pmir|iti-93|iti-94|subscription|outbox|feed' | tail -25 | sed 's/^/        /'
  done
}

# The id of the PERSON that declares the clinical pseudonym `pseudonym`, empty for none.
hp_holder() {
  local pseudonym="$1"
  hdc exec -T ferroehr-postgres psql -qtAX -U "${PG_INIT_USER:-ferroehr}" -d "${PG_INIT_DB:-ferroehr}" \
    -c "SELECT holder_id FROM party.binding_record_subject
      WHERE namespace = '$HP_CLINICAL' AND subject_id = '$pseudonym'" 2>/dev/null </dev/null
}

# Commits the patient PERSON `body`, which declares the clinical pseudonym `pseudonym`; its id
# in `hv <name>`. The feed makes a PERSON of a patient it hears of, so one of the two comes
# first: on `409` the PERSON that declares the pseudonym is the patient's.
hp_patient_person() {
  local name="$1" body="$2" pseudonym="$3" holder
  h_party "$name" person "$body" && return 0
  [[ "$H_CODE" = 409 ]] || return 1
  holder="$(hp_holder "$pseudonym")"
  hv_set "$name" "$holder"
  [[ -n "$holder" ]]
}

# The PIX merge and the steward revert, on the pixm stack hospital_pixm set
# up: Lisa under Cardiology's care, her duplicate record with an EHR of its
# own, merged into hers and split again.
# Lisa and her duplicate record: fed to FerroPIX, each with its patient
# PERSON and EHR, Lisa under Cardiology's care and the duplicate record holding
# vital signs. Written in hospital_pixm's setup, before the controller's
# ACCESS_POLICY holds every write to its rules.
hospital_pix_patients() {
  local fed mrn pseudonym
  # Before the first patient: each message of the feed writes a record subject.
  H_CLIENT_ISSUER=http://localhost:8180/quickstart h_client pix ferropix "$(hv hospital)" "$(j_capability "$(j_operation write_care_relationship)")" \
    || h_fail_call "FerroPIX's feed client, which writes record subjects"
  for mrn in lisa-0001 lisa-0002; do
    fed="$(pix_feed "$mrn")"
    [[ "$fed" = 200 || "$fed" = 201 ]] || probe_fail "200 or 201 for the ITI-104 feed of $mrn" "$fed"
  done
  pseudonym="$(hp_pseudonym lisa-0001)"
  hp_patient_person person_lisa "$(j_patient "Lisa Bos" lisa-0001 "$pseudonym")" "$pseudonym" \
    || h_fail_call "Lisa's patient PERSON"
  hp_ehr lisa "$pseudonym" || h_fail_call "Lisa's EHR"
  # With its end, as j_care_of requires of a relationship no relationship_validity entry covers (#6073).
  h_care care_lisa_cardiology 1 admin "$(j_care_of "$(hv person_lisa)" GROUP "$(hv cardiology)" \
    "$(j_dates "$(h_day -5)" "$(h_day 30)")")" || h_fail_call "Lisa's admission to Cardiology"
  pseudonym="$(hp_pseudonym lisa-0002)"
  hp_patient_person person_lisa_dup "$(j_patient "L. Bos" lisa-0002 "$pseudonym")" "$pseudonym" \
    || h_fail_call "the duplicate record's patient PERSON"
  hp_ehr lisa_dup "$pseudonym" || h_fail_call "the duplicate record's EHR"
  h_commit c_lisa_dup 2 p:anna "$(hv ehr_lisa_dup)" "$H_T_VITALS" \
    || h_fail_call "vital signs in the duplicate record"
  hp_whose_patients
}

# A steward merges the record `hv pix_<name>_dup` into `hv pix_<name>` in FerroPIX.
hp_merge() {
  local name="$1"
  hp_steward GET "/operator/merges/preview?survivor=$(hv "pix_$name")&merged=$(hv "pix_${name}_dup")"
  [[ "$PIX_CODE" = 200 ]] || probe_fail "200 for the merge preview" "$PIX_CODE ${PIX_BODY:0:300}"
  hp_steward POST /operator/merges "$(jq -c --arg r "the same patient" \
    '{survivor:.survivor.id,survivor_version:.survivor.version,merged:.merged.id,
      merged_version:.merged.version,reason:$r}' <<<"$PIX_BODY")"
  [[ "$PIX_CODE" = 200 || "$PIX_CODE" = 201 ]] || probe_fail "the steward's merge" "$PIX_CODE ${PIX_BODY:0:300}"
  hv_set "pix_merge_$name" "$(jq -r '.merge // empty' <<<"$PIX_BODY")"
}

# A steward undoes that merge; the answer stays in PIX_BODY.
hp_revert() {
  local name="$1"
  hp_steward GET "/operator/merges/preview?revert=$(hv "pix_merge_$name")"
  [[ "$PIX_CODE" = 200 ]] || probe_fail "200 for the revert preview" "$PIX_CODE ${PIX_BODY:0:300}"
  hp_steward POST "/operator/merges/$(hv "pix_merge_$name")/revert" "$(jq -c --arg r "two patients" \
    '{survivor_version:.survivor.version,reason:$r}' <<<"$PIX_BODY")"
  [[ "$PIX_CODE" = 200 || "$PIX_CODE" = 201 ]] || probe_fail "the steward's revert" "$PIX_CODE ${PIX_BODY:0:300}"
}

# Runs `ferroehr pmir` with the arguments on instance 1, as the operator of the probe.
hp_pmir() {
  hdc exec -T ferroehr /usr/local/bin/ferroehr pmir "$@" --operator probe
}

# Finds the document Dr. Jansen wrote into Lisa's record while it was merged in the
# review of the undone merge, and moves it into the other record.
hp_undone_merge() {
  local merge object moved
  object="$(hv c_meanwhile)"
  object="${object%%::*}"
  merge="$(hp_pmir undone-merges | jq -r '.undone_merges[0].id // empty')"
  [[ -n "$merge" ]] || probe_fail "the undone merge" "none is listed"
  assert_eq "open $(hv ehr_lisa)" \
    "$(hp_pmir undone-merge "$merge" | jq -r --arg o "$object" \
      '"\(.state) \(.documents[] | select(.object_id == $o) | .ehr_id)"')" \
    "the review names the document and the record it stands in"
  h_call 2 p:anna GET "/ehr/$(hv ehr_lisa)/ehr_status" "" TREAT
  assert_eq "200 1" "$H_CODE $(grep -ciE '^ferroehr-notices:.*undone-merge=' <<<"$H_HEADERS")" \
    "Dr. Jansen is told that Lisa's record is under review"
  moved="$(jq -nc --arg o "$object" '{decision:"move",objects:[$o],reason:"written for the other patient"}' \
    | hp_pmir decide "$merge" \
    | jq -r --arg o "$object" '.documents[] | select(.object_id == $o) | "\(.decided.decision) \(.decided.to_ehr_id)"')"
  assert_eq "move $(hv ehr_lisa_dup)" "$moved" "the document is moved into the other record"
  h_call 1 p:anna GET "/ehr/$(hv ehr_lisa)/composition/$object" "" TREAT
  assert_eq "204" "$H_CODE" "Lisa's record holds it no longer"
}

# Waits until a FerroPIX that cannot reach FerroEHR has set the subscription to
# `error`: the bounds of `[pmir.feed]` are spent on the first message.
hp_feed_stopped() {
  local tries=0 attempts=0
  while (( tries < 30 )); do
    hp_steward GET /operator/deliveries
    attempts="$(jq -r '[.behind[]? | .attempts] | max // 0' <<<"$PIX_BODY")"
    (( attempts >= 2 )) && return 0
    tries=$((tries + 1))
    sleep 2
  done
  probe_fail "a feed FerroEHR does not take" "$PIX_CODE ${PIX_BODY:0:300}"
}

# Waits until instance `n` holds the feed for whole, and asserts that it says it
# was not (#8342).
hp_feed_whole() {
  local n="$1" service=ferroehr tries=0 standing=""
  [[ "$n" = 1 ]] || service="ferroehr-$n"
  while (( tries < 60 )); do
    standing="$(hdc exec -T "$service" /usr/local/bin/ferroehr pmir list --operator probe 2>/dev/null \
      | jq -r '.feed | if . == null then "unchecked"
      elif .stopped_since then "stopped" elif .reading_since then "reading"
      elif .behind_until then "whole again" else "whole" end' || true)"
    [[ "$standing" = "whole again" ]] && break
    tries=$((tries + 1))
    sleep 2
  done
  [[ "$standing" = "whole again" ]] || hp_feed_log
  assert_eq "whole again" "$standing" "the feed is whole again on instance $n"
}

# Feeds `value` of the domain `system` to FerroPIX as `client`: one patient's name and birth
# date, the register's number `register`, and the hospital's number `mrn` when a laboratory
# states one. Two records join in FerroPIX by the register's number, the name and the date.
hp_feed_numbered() {
  local client="$1" system="$2" value="$3" register="$4" given="$5" mrn="${6:-}" code
  code="$(curl -s -o /dev/null -w '%{http_code}' -X PUT -H 'Host: localhost:8090' \
    -H "Authorization: Bearer $(hp_token "$client" system/Patient.cud)" \
    -H 'Content-Type: application/fhir+json' "$HP_PIX/fhir/Patient?identifier=$system%7C$value" \
    --data-binary "$(jq -nc --arg s "$system" --arg v "$value" --arg r "$HP_REGISTER" --arg n "$register" \
      --arg h "$HP_SOURCE" --arg m "$mrn" --arg g "$given" \
      '{resourceType:"Patient",identifier:([{system:$s,value:$v},{system:$r,value:$n}]
          + if $m == "" then [] else [{system:$h,value:$m}] end),
        name:[{family:"Mulder",given:($g | split(" "))}],birthDate:"1961-03-14"}')")"
  [[ "$code" = 200 || "$code" = 201 ]] || probe_fail "200 or 201 for the feed of $value" "$code"
}

# Two patients of one name and birth date, nora-0001 and nora-0002, each with a PERSON, an EHR
# and an admission, and the laboratory's record of the second one filed under the number of the
# first: one person, with a result of each patient in the EHR of nora-0001. Written before the
# controller's ACCESS_POLICY.
hp_whose_patients() {
  local n pseudonym
  # A PERSON with a number of the laboratory and one with a number of the register tell
  # FerroEHR the type to write a linked one of that domain with.
  hp_feed_numbered "$HP_LAB_CLIENT" "$HP_LAB" lab-type R-type-1 Ida
  h_party person_labtype person "$(HP_SOURCE="$HP_LAB" j_patient "Ida Mulder" lab-type \
    "$(HP_SOURCE="$HP_LAB" hp_pseudonym lab-type)")" || h_fail_call "the PERSON of lab-type"
  hp_feed_numbered quickstart-source "$HP_SOURCE" type-0002 R-type-2 Jet
  h_party person_regtype person "$(HP_SOURCE="$HP_REGISTER" j_patient "Jet Mulder" R-type-2 \
    "$(hp_pseudonym type-0002)")" || h_fail_call "the PERSON of R-type-2"

  for n in 1 2; do hp_feed_numbered quickstart-source "$HP_SOURCE" "nora-000$n" "R-nora-$n" Nora; done
  hp_feed_numbered "$HP_LAB_CLIENT" "$HP_LAB" lab-nora R-nora-1 Nora nora-0001
  for n in 1 2; do
    pseudonym="$(hp_pseudonym "nora-000$n")"
    hv_set "pseudonym_nora$n" "$pseudonym"
    hp_patient_person "person_nora$n" "$(j_patient "Nora Mulder" "nora-000$n" "$pseudonym")" "$pseudonym" \
      || h_fail_call "the PERSON of nora-000$n"
    h_care "care_nora$n" 1 admin "$(j_care_of "$(hv "person_nora$n")" GROUP "$(hv cardiology)" \
      "$(j_dates "$(h_day -5)" "$(h_day 30)")")" || h_fail_call "the admission of nora-000$n"
    hp_ehr "nora$n" "$pseudonym" || h_fail_call "the EHR of nora-000$n"
  done
  h_commit c_nora 1 p:anna "$(hv ehr_nora1)" "$H_T_VITALS" || h_fail_call "a result of nora-0001"
  h_commit c_nora_lab 2 p:anna "$(hv ehr_nora1)" "$H_T_VITALS" \
    || h_fail_call "the laboratory's result, filed at nora-0001"
  hp_apart_patients
}

# Reads the EHR `ehr` through both instances until each answers `expected`, at most a minute
# each: `<status> <0 or 1>`, the second whether the answer says that the record is in doubt.
hp_record_until() {
  local ehr="$1" expected="$2" what="$3" n tries seen
  for n in 1 2; do
    for (( tries = 0; tries < 30; tries++ )); do
      h_call "$n" p:anna GET "/ehr/$ehr/ehr_status" "" TREAT
      seen="$H_CODE $(grep -ciE '^ferroehr-notices:.*record-in-doubt=' <<<"$H_HEADERS" || true)"
      [[ "$seen" = "$expected" ]] && break
      sleep 2
    done
    assert_eq "$expected" "$seen" "$what (instance $n)"
  done
}

# The laboratory corrects the number of its record, so the pseudonym can be of either patient,
# and a steward answers that it is the second one's.
hp_whose() {
  local n first second question pseudonym
  # Another given name has FerroPIX announce each identity once its PERSON is there.
  for n in 1 2; do hp_feed_numbered quickstart-source "$HP_SOURCE" "nora-000$n" "R-nora-$n" "Nora Alida"; done
  first="$(hp_person nora-0001)"
  second="$(hp_person nora-0002)"
  [[ -n "$first" && -n "$second" && "$first" != "$second" ]] || probe_fail "two patients" "$first $second"
  assert_eq "$first" "$(HP_SOURCE="$HP_LAB" hp_person lab-nora)" "the laboratory's record is at nora-0001"
  hp_record_until "$(hv ehr_nora1)" "200 0" "nothing is in doubt before the correction"

  hp_feed_numbered "$HP_LAB_CLIENT" "$HP_LAB" lab-nora R-nora-2 Nora nora-0002
  assert_eq "$second" "$(HP_SOURCE="$HP_LAB" hp_person lab-nora)" "the correction moves the record to nora-0002"
  hp_steward GET /operator/pseudonyms/questions
  question="$(jq -r --arg p "$first" 'first(.rows[]? | select(.first.person == $p) | .id) // empty' <<<"$PIX_BODY")"
  [[ -n "$question" ]] || probe_fail "a question about the pseudonym of nora-0001" "$PIX_CODE ${PIX_BODY:0:300}"
  hp_record_until "$(hv ehr_nora1)" "200 1" "the record stays open, and says that it is in doubt"

  hp_steward POST "/operator/pseudonyms/questions/$question/answer" \
    "$(jq -nc --arg w "$second" '{whose:$w,reason:"asked both patients"}')"
  [[ "$PIX_CODE" = 200 || "$PIX_CODE" = 201 ]] || probe_fail "the steward's answer" "$PIX_CODE ${PIX_BODY:0:300}"
  hp_record_until "$(hv ehr_nora1)" "200 0" "after the answer nothing is in doubt"
  pseudonym="$(hp_pseudonym nora-0001)"
  [[ -n "$pseudonym" && "$pseudonym" != "$(hv pseudonym_nora1)" ]] \
    || probe_fail "another pseudonym for nora-0001" "${pseudonym:-none}"
  for n in 1 2; do
    hp_other_ehrs "$n" "$(hv ehr_nora2)" "$(hv ehr_nora1)" "nora-0002 has the record on instance $n"
    hp_read_until "$n" p:anna "$(hv ehr_nora1)" c_nora_lab 200 "with the laboratory's result on instance $n"
    h_call "$n" p:anna GET "/ehr?subject_id=$pseudonym&subject_namespace=$(jq -rn --arg c "$HP_CLINICAL" '$c|@uri')" "" TREAT
    assert_eq "404" "$H_CODE" "no record opens at nora-0001 on instance $n"
  done
}

# The one patient `name` of FerroPIX, whose pseudonym is made now: a PERSON, an admission and
# an EHR with a result.
hp_joined_patient() {
  local name="$1" pseudonym
  pseudonym="$(hp_pseudonym "$name-0001")"
  hp_patient_person "person_$name" "$(j_patient "${name^} Mulder" "$name-0001" "$pseudonym")" "$pseudonym" \
    || h_fail_call "the PERSON of $name"
  h_care "care_$name" 1 admin "$(j_care_of "$(hv "person_$name")" GROUP "$(hv cardiology)" \
    "$(j_dates "$(h_day -5)" "$(h_day 30)")")" || h_fail_call "the admission of $name"
  hp_ehr "$name" "$pseudonym" || h_fail_call "the EHR of $name"
  h_commit "c_$name" 1 p:anna "$(hv "ehr_$name")" "$H_T_VITALS" || h_fail_call "a result of $name"
}

# Three times two records that are one person while the pseudonym is made: mila and nell, each
# a record of the hospital and one of the laboratory with one number of the register, and olga,
# two records of the hospital a steward merged. Written before the controller's ACCESS_POLICY.
hp_apart_patients() {
  local name mrn fed
  for name in mila nell; do
    hp_feed_numbered quickstart-source "$HP_SOURCE" "$name-0001" "R-$name" "${name^}"
    hp_feed_numbered "$HP_LAB_CLIENT" "$HP_LAB" "lab-$name" "R-$name" "${name^}"
    assert_eq "$(hp_person "$name-0001")" "$(HP_SOURCE="$HP_LAB" hp_person "lab-$name")" "$name is one person"
    hp_joined_patient "$name"
  done
  # FerroPIX merges no two patients with different numbers of one register, so these have none.
  for mrn in olga-0001 olga-0002; do
    fed="$(hp_feed "$mrn" Mulder Olga)"
    [[ "$fed" = 200 || "$fed" = 201 ]] || probe_fail "200 or 201 for the feed of $mrn" "$fed"
  done
  hv_set pix_olga "$(hp_person olga-0001)"
  hv_set pix_olga_dup "$(hp_person olga-0002)"
  hp_merge olga
  hp_joined_patient olga
}

# Has FerroPIX announce `name` once the PERSON is there, by another given name, and asserts
# that the record opens without a notice.
hp_announced() {
  local name="$1"
  hp_feed_numbered quickstart-source "$HP_SOURCE" "$name-0001" "$2" "${name^} Alida"
  hp_record_until "$(hv "ehr_$name")" "200 0" "the record of $name opens while the two are one"
}

# A steward takes the laboratory's record out of the person of `name`; the answer stays in
# PIX_BODY.
hp_take_out() {
  local name="$1" person
  person="$(hp_person "$name-0001")"
  hp_steward GET "/operator/persons/$person"
  [[ "$PIX_CODE" = 200 ]] || probe_fail "200 for the person of $name" "$PIX_CODE ${PIX_BODY:0:300}"
  hp_steward POST "/operator/persons/$person/separate" "$(jq -c --arg s "$HP_LAB" \
    '.records[] | select(.domain.system == $s) | {record:.id,version,reason:"two patients"}' <<<"$PIX_BODY")"
  [[ "$PIX_CODE" = 200 ]] || probe_fail "the record of the laboratory taken out" "$PIX_CODE ${PIX_BODY:0:300}"
}

# Waits until every subscriber has taken what FerroPIX sent.
hp_all_taken() {
  local tries
  for (( tries = 0; tries < 30; tries++ )); do
    hp_steward GET /operator/deliveries
    [[ "$PIX_CODE" = 200 && "$(jq -r '.behind | length' <<<"$PIX_BODY")" = 0 ]] && return 0
    sleep 2
  done
  probe_fail "FerroEHR takes every message" "$PIX_CODE ${PIX_BODY:0:300}"
}

# After a steward took the two of `name` apart, with FerroPIX's answer in PIX_BODY: the record
# of their time as one stays open and says that it is in doubt. Once the steward answered that
# its pseudonym is `whose`, it opens for nobody (`neither`) or for the patient of the number
# `value` of `system` (`second`). Dr. Jansen treats both.
hp_apart() {
  local name="$1" system="$2" value="$3" whose="$4" question second one pseudonym person="" n tries
  local -a closed
  question="$(jq -r '.questions[0] // empty' <<<"$PIX_BODY")"
  [[ -n "$question" ]] || probe_fail "a question about the pseudonym of $name" "${PIX_BODY:0:300}"
  second="$(HP_SOURCE="$system" hp_person "$value")"
  [[ -n "$second" && "$second" != "$(hp_person "$name-0001")" ]] || probe_fail "two patients" "${second:-none}"
  hp_record_until "$(hv "ehr_$name")" "200 1" "nobody knows whose the record is yet: it stays open, and says that it is in doubt"

  pseudonym="$(HP_SOURCE="$system" hp_pseudonym "$value")"
  for (( tries = 0; tries < 30; tries++ )); do
    person="$(hp_holder "$pseudonym")"
    [[ -n "$person" ]] && break
    sleep 2
  done
  [[ -n "$person" && "$person" != "$(hv "person_$name")" ]] \
    || probe_fail "a PERSON of the second patient" "${person:-none}"
  h_care "care_${name}_second" 1 admin "$(j_care_of "$person" GROUP "$(hv cardiology)" \
    "$(j_dates "$(h_day -5)" "$(h_day 30)")")" || h_fail_call "the admission of the second patient"

  [[ "$whose" = second ]] && whose="$second"
  hp_steward POST "/operator/pseudonyms/questions/$question/answer" \
    "$(jq -nc --arg w "$whose" '{whose:$w,reason:"asked both patients"}')"
  [[ "$PIX_CODE" = 200 || "$PIX_CODE" = 201 ]] || probe_fail "the steward's answer" "$PIX_CODE ${PIX_BODY:0:300}"
  hp_all_taken
  closed=("$(hp_pseudonym "$name-0001")")
  [[ "$whose" = neither ]] && closed+=("$pseudonym")
  for n in 1 2; do
    if [[ "$whose" = neither ]]; then
      hp_read_until "$n" p:anna "$(hv "ehr_$name")" "c_$name" 403 "the record opens for neither on instance $n"
    else
      hp_read_until "$n" p:anna "$(hv "ehr_$name")" "c_$name" 200 "the second patient has the record on instance $n"
    fi
    for one in "${closed[@]}"; do
      h_call "$n" p:anna GET "/ehr?subject_id=$one&subject_namespace=$(jq -rn --arg c "$HP_CLINICAL" '$c|@uri')" "" TREAT
      assert_eq "404" "$H_CODE" "no record opens at a patient's own pseudonym on instance $n"
    done
  done
}


hospital_pix_merge() {
  probe "P-HOSP-PIX-SETUP" "$PROBE_WORKING" "server" "#5693" \
    "Lisa and her duplicate record, fed to FerroPIX, each with its PERSON and EHR"
  local fed mrn n
  # The ADT system corrects both records' names now that each PERSON carries
  # its record's identifier: FerroPIX announces each change, and FerroEHR
  # binds each identity to its PERSON before the merge arrives.
  for mrn in lisa-0001 lisa-0002; do
    fed="$(hp_feed "$mrn" Bos Lisa)"
    [[ "$fed" = 200 || "$fed" = 201 ]] || probe_fail "200 or 201 for the corrected feed of $mrn" "$fed"
  done
  hv_set pix_lisa "$(hp_person lisa-0001)"
  hv_set pix_lisa_dup "$(hp_person lisa-0002)"
  [[ -n "$(hv pix_lisa)" && -n "$(hv pix_lisa_dup)" ]] || probe_fail "both FerroPIX persons" "missing"
  hp_read_until 1 p:anna "$(hv ehr_lisa_dup)" c_lisa_dup 403 \
    "Dr. Jansen has no care relationship to the duplicate record's patient yet"
  probe_done

  probe "P-HOSP-PIX-MERGE" "$PROBE_WORKING" "server" "#5693" \
    "a steward's merge in FerroPIX reaches the duplicate record's EHR on both instances"
  hp_merge lisa
  hp_read_until 2 p:anna "$(hv ehr_lisa_dup)" c_lisa_dup 200 \
    "after the merge Dr. Jansen reads the duplicate record under Lisa's care relationship"
  hp_read_until 1 p:anna "$(hv ehr_lisa_dup)" c_lisa_dup 200 \
    "the merge holds on the other instance"
  [[ "$H_CODE" = 200 ]] || hp_feed_log
  for n in 1 2; do
    hp_other_ehrs "$n" "$(hv ehr_lisa)" "$(hv ehr_lisa_dup)" "Lisa's record names the duplicate on instance $n"
    hp_other_ehrs "$n" "$(hv ehr_lisa_dup)" "$(hv ehr_lisa)" "the duplicate names Lisa's record on instance $n"
  done
  h_commit c_meanwhile 1 p:anna "$(hv ehr_lisa)" "$H_T_VITALS" \
    || h_fail_call "vital signs written while the two were merged"
  probe_done

  probe "P-HOSP-PIX-REVERT" "$PROBE_WORKING" "server" "#5693" \
    "a steward's revert in FerroPIX splits the duplicate record off again on both instances"
  hp_revert lisa
  hp_read_until 1 p:anna "$(hv ehr_lisa_dup)" c_lisa_dup 403 \
    "after the revert Dr. Jansen is refused the duplicate record again"
  hp_read_until 2 p:anna "$(hv ehr_lisa_dup)" c_lisa_dup 403 \
    "the revert holds on the other instance"
  for n in 1 2; do
    hp_other_ehrs "$n" "$(hv ehr_lisa)" "" "after the revert Lisa's record names no other on instance $n"
  done
  probe_done

  probe "P-HOSP-PIX-UNDONE" "$PROBE_WORKING" "server" "#8332" \
    "what was written while the two were merged is named, and an administrator moves it into the other record"
  hp_undone_merge
  probe_done

  probe "P-HOSP-PIX-WHOSE" "$PROBE_WORKING" "server" "#8840" \
    "a record in question between two patients stays open with a notice, and follows the steward's answer"
  hp_whose
  probe_done

  probe "P-HOSP-PIX-APART" "$PROBE_WORKING" "server" "#8840" \
    "a record taken out of a patient, with an answer that nobody can tell: the record then opens for neither"
  hp_announced mila R-mila
  hp_take_out mila
  hp_apart mila "$HP_LAB" lab-mila neither
  probe_done

  probe "P-HOSP-PIX-APART-SECOND" "$PROBE_WORKING" "server" "#8840" \
    "a record taken out of a patient, with an answer that the pseudonym is the second one's: the record is theirs"
  hp_announced nell R-nell
  hp_take_out nell
  hp_apart nell "$HP_LAB" lab-nell second
  probe_done

  probe "P-HOSP-PIX-REVERT-NOBODY" "$PROBE_WORKING" "server" "#8840" \
    "an undone merge, with an answer that nobody can tell: the record then opens for neither"
  fed="$(hp_feed olga-0001 Mulder "Olga Alida")"
  [[ "$fed" = 200 || "$fed" = 201 ]] || probe_fail "200 or 201 for the corrected feed of olga-0001" "$fed"
  hp_record_until "$(hv ehr_olga)" "200 0" "the record of olga opens while the two are one"
  hp_revert olga
  hp_apart olga "$HP_SOURCE" olga-0002 neither
  probe_done

  probe "P-HOSP-PIX-STOPPED" "$PROBE_WORKING" "server" "#8342" \
    "a revert made while FerroEHR was away, past FerroPIX's last attempt, splits the record off once it is back"
  hp_merge lisa
  hp_read_until 1 p:anna "$(hv ehr_lisa_dup)" c_lisa_dup 200 \
    "merged again, Dr. Jansen reads the duplicate record"
  hdc stop ferroehr ferroehr-2 >/dev/null 2>&1
  hp_revert lisa
  hp_feed_stopped
  hospital_restart || probe_fail "both instances back" "not ready"
  for n in 1 2; do
    hp_read_until "$n" p:anna "$(hv ehr_lisa_dup)" c_lisa_dup 403 \
      "the missed revert is applied, and Dr. Jansen is refused the duplicate record on instance $n"
    hp_feed_whole "$n"
  done
  probe_done
}

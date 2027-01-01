#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The hospital scenario family (#5610).
#
# One controller runs FerroEHR behind FerroSMART (#5832), the family's SMART
# authorization server, which issues every token the scenario presents, with
# Keycloak or ZITADEL upstream for login only (PROBE_HOSPITAL_UPSTREAM,
# hospital_smart.sh), and two instances on one PostgreSQL. Everything is set
# up through public interfaces
# alone: SCIM for the people, the demographic API for their roles and care
# relationships, ITS-REST for the record and its EHR_ACCESS, and the admin API
# for the ACCESS_POLICY. Every assertion is observed over HTTP, half of them
# through the second instance, so a change made on one must decide the next
# request on the other.
#
# Sourced by scripts/deploy-probe.sh after oidc.sh, signing_pgp.sh,
# replicas.sh and hospital_smart.sh, whose helpers it reuses; never run
# directly.

# The second instance's port; the replicas family's 18081 stays its own.
HOSPITAL_REPLICA_PORT="${PROBE_HOSPITAL_REPLICA_PORT:-18082}"
H1="$CDR"
H2="http://localhost:${HOSPITAL_REPLICA_PORT}"
HB="/ferroehr/rest/openehr/v1"
HX="/ferroehr/rest/extensions/v1"
H_ISSUER_HTTP="http://localhost:${FERROEHR_ISSUER_PORT}"
H_TERM="openehr_access"
H_PURPOSE="x-purpose-of-use"
# The header a justified access states its reason in, and the reason every
# emergency of the scenario states (#6587).
H_REASON="x-access-reason"
H_EMERGENCY_REASON="Unresponsive%20in%20the%20emergency%20room"
# The hospital's role code system, the jurisdiction terminology its ROLEs are
# named in.
H_ROLES="urn:example:hospital-roles"

# ── The stack ─────────────────────────────────────────────────────────────────

# The overlay of this family, written to `out`: FerroSMART trusted as an
# issuer of persons and of roles on both instances, break-glass and the
# purposes, and the one-shot that grants the SCIM client. FerroSMART's
# audience is the openEHR base the server derives from its public URL.
hospital_overlay() {
  local out="$1"
  {
    cat <<YAML
x-hospital-env: &hospital-env
  FERROEHR__AUTH__ISSUER__QUICKSTART__AUDIENCE: ferroehr-scim,ferroehr-system
  FERROEHR__AUTH__ISSUER__FERROSMART__ISSUER: $HS_ISSUER
  FERROEHR__AUTH__ISSUER__FERROSMART__PARTY__IDENTIFIER_ISSUER: $HS_LOGIN_ISSUER
  FERROEHR__AUTH__ISSUER__FERROSMART__PARTY__IDENTIFIER_TYPE: login
  FERROEHR__AUTHZ__RBAC__ROLE_ISSUERS: ferrosmart
  FERROEHR__AUTHZ__RBAC__ENABLED: "true"
  FERROEHR__AUDIT__PURPOSE_CODES: TREAT,ETREAT
  FERROEHR__AUTHZ__GRANTS__ALLOWED: commit_composition,query_system_wide,scim_provision,hold_scopes,access_service,write_access_policy,write_care_relationship
  FERROEHR__AUTH__SMART__DISCOVERY: "true"
  FERROEHR__AUTH__DESCRIBED_ISSUER: ferrosmart
  FERROEHR__SERVER__PUBLIC_BASE_URL: http://localhost:8080
  # The second instance reads the same terminology server as the first, which
  # docker-compose.terminology.yml points at it.
  FERROEHR__TERMINOLOGY__ENDPOINT__URL: http://ferroterm:8080/r4b
  # ferrohealth-smart logs why it refuses a token at debug, and nowhere else;
  # the telemetry key is set because compose sets it, which outranks RUST_LOG.
  FERROEHR__TELEMETRY__FILTER: info,ferrohealth_smart=debug
  # The date of birth of the patient template, which the viewer's cohort counts an age by.
  FERROEHR__PRIVACY__COHORT__PREDICATES__AGE_BAND__ARCHETYPE: openEHR-DEMOGRAPHIC-PERSON.patient.v3
  FERROEHR__PRIVACY__COHORT__PREDICATES__AGE_BAND__NODE: id4
  FERROEHR__PRIVACY__COHORT__PREDICATES__AGE_BAND__KIND: birth_date
services:
  # The quickstart issuer signs FerroPIX's PMIR feed token for FerroEHR's
  # \`ferroehr-system\` audience, which the \`quickstart\` issuer accepts above; any other
  # client credentials request keeps the quickstart's FerroPIX audience.
  identity-issuer:
    environment:
      JSON_CONFIG: >-
        {"tokenCallbacks":[{"issuerId":"quickstart",
        "requestMappings":[{"requestParam":"scope","match":"ferroehr/scim",
        "claims":{"sub":"\$\${clientId}","client_id":"\$\${clientId}",
        "aud":["ferroehr-scim"],"scope":"\$\${scope}"}},
        {"requestParam":"scope","match":"ferroehr/pmir",
        "claims":{"sub":"\$\${clientId}","client_id":"\$\${clientId}",
        "aud":["ferroehr-system"],"scope":"\$\${scope}"}},
        {"requestParam":"grant_type","match":"client_credentials",
        "typeHeader":"at+jwt","claims":{"sub":"\$\${clientId}","client_id":"\$\${clientId}",
        "aud":["http://localhost:8090/fhir"],"scope":"\$\${scope}"}}]}]}
  ferroehr:
    environment: *hospital-env
  ferroehr-2:
    depends_on:
      ferrosmart:
        condition: service_healthy
    environment: *hospital-env
  ferrosmart-clients:
    command: [client, apply, $(hs_document_paths)]
  # The viewer launches the hospital's app from a record (#7779), through
  # FerroSMART's EHR launch under its own client.
  ferroehr-viewer:
    environment:
      # The access policy requires a purpose of use for every access.
      FERROEHR_VIEWER__CDR__PURPOSE_OF_USE: TREAT
      FERROEHR_VIEWER__LAUNCH__RESOURCE: $HS_BASE
      FERROEHR_VIEWER__LAUNCH__APP__0__NAME: Hospital app
      FERROEHR_VIEWER__LAUNCH__APP__0__CLIENT_ID: $HS_APP
      FERROEHR_VIEWER__LAUNCH__APP__0__LAUNCH_URL: $HS_LAUNCH_URL
  # Grants the SCIM client \`hospital-scim\` scim_provision in the CDR for
  # FerroSMART's binding issuer, on the operator's authority, as the
  # quickstart's ferroehr-grant does for its own client.
  ferroehr-grant-ferrosmart:
    image: \${FERROEHR_IMAGE:-ghcr.io/ferrohealth/ferroehr:main}
    network_mode: service:identity-issuer
    depends_on:
      ferroehr:
        condition: service_healthy
    environment:
      FERROEHR_CONFIG: /etc/ferroehr/ferroehr.toml
      FERROEHR__DATABASE__URL: postgres://\${PG_INIT_USER:-ferroehr}:\${PG_INIT_PASSWORD:-ferroehr}@ferroehr-postgres:5432/\${PG_INIT_DB:-ferroehr}?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt
      FERROEHR__USAGE_REPORT__ENABLED: "false"
    configs:
      - source: ferroehr-config\${FERROEHR_EHR_INDEX:+-\${FERROEHR_EHR_INDEX}}
        target: /etc/ferroehr/ferroehr.toml
    volumes:
      - db-ca:/etc/ferroehr-db-ca:ro
    command: [party-binding, grant, --issuer, $HS_ISSUER, --client-id, hospital-scim,
      --operation, scim_provision, --element, binding_issuer=$HS_LOGIN_ISSUER,
      --element, token_scope=ferroehr/scim]
    tmpfs:
      - /tmp
    cap_drop: [ALL]
    security_opt:
      - no-new-privileges:true
    restart: "no"
YAML
  } > "$out"
  printf '%s' "$out"
}

# The compose files of the stack; the key overlay is written once per run.
hospital_files() {
  HOSPITAL_FILES=(-f docker-compose.yml -f docker-compose.ferrosmart.yml
    -f "docker-compose.ferrosmart-$HS_UPSTREAM.yml"
    -f docker-compose.terminology.yml -f docker-compose.replicas.yml -f "$HOSPITAL_KEY_OVERLAY"
    -f "$(hospital_overlay "$PROBE_TMP/hospital.yml")")
}

hdc() { dc "${HOSPITAL_FILES[@]}" --profile replicas --profile s3 --profile viewer "$@"; }

# Brings the whole stack up on fresh volumes, its EHR subjects named in
# `namespace` for FerroSMART's picker: the upstream provider, FerroSMART, both
# instances, the viewer, the bucket, the provisioning of the Basic user and
# the grant of the SCIM client, all at once, since an instance reads
# FerroSMART's metadata in the background and is ready once it has.
hospital_up() {
  local namespace="${1:-demographic}"
  export FERROEHR_REPLICA_PORT="$HOSPITAL_REPLICA_PORT"
  hs_export "$namespace"
  FERROEHR_VIEWER_APP_KEY="$(openssl rand -base64 32)"
  export FERROEHR_VIEWER_APP_KEY
  # The overlay changes the identity issuer that both instances share a
  # network namespace with, so the quickstart goes down first, its volumes
  # with it: the hospital starts on a database of its own.
  hdc down -v --remove-orphans >/dev/null 2>&1 || true
  hs_prepare "$namespace" || return 1
  # shellcheck disable=SC2046 # one word per service
  hdc up -d --wait $(hs_upstream_services) ferrosmart ferrosmart-console ferroehr ferroehr-2 ferroehr-viewer \
    seaweedfs seaweedfs-init ferroehr-provision >/dev/null 2>&1
  hdc up ferroehr-grant-ferrosmart >/dev/null 2>&1
  wait_http "$HS_ISSUER/.well-known/smart-configuration" 60 \
    && wait_http "$HS_CONSOLE/up" 60 \
    && wait_http "$H1/health/readiness" 120 && wait_http "$H2/health/readiness" 120
}

# Restarts both instances on the compose files `hospital_files` set last.
hospital_restart() {
  hdc up -d --wait --force-recreate --no-deps ferroehr >/dev/null 2>&1
  hdc up -d --wait --force-recreate --no-deps ferroehr-2 >/dev/null 2>&1
  wait_http "$H1/health/readiness" 120 && wait_http "$H2/health/readiness" 120
}

# Takes the stack down with its volumes, so no other family inherits the
# hospital's parties, and brings the quickstart back as the families after
# this one expect it.
hospital_down() {
  hdc down -v --remove-orphans >/dev/null 2>&1 || true
  compose_up ferroehr seaweedfs seaweedfs-init ferroehr-provision
  wait_http "$CDR/health/readiness" 90 || true
}

# ── Calling the instances ─────────────────────────────────────────────────────

# The base URL of instance `n` (1 or 2).
h_base() { local n="$1"; if [[ "$n" = 2 ]]; then printf '%s' "$H2"; else printf '%s' "$H1"; fi; }

# The Authorization header value of the caller `who`: `admin` (the Basic
# first administrator), `p:<user>` (a professional through the hospital's
# app), `sys:<client>` (a Backend Services client), `scim` (the SCIM client)
# or `pt:<login>:<ehr>` (a patient's standalone launch for the EHR `ehr`);
# every token but the Basic credential is FerroSMART's (hospital_smart.sh).
h_auth() {
  local who="$1" token=""
  case "$who" in
    admin) printf 'Basic %s' "$(printf 'ferroehr:ferroehr' | base64)"; return 0 ;;
    p:*) token="$(hs_person_token "${who#p:}")" ;;
    sys:*) token="$(hs_system_token "${who#sys:}" "$HS_SYSTEM_SCOPE")" ;;
    scim) token="$(hs_system_token hospital-scim ferroehr/scim)" ;;
    pt:*) local rest="${who#pt:}"; token="$(hs_patient_token "${rest%%:*}" "${rest#*:}")" ;;
    *) printf 'none'; return 0 ;;
  esac
  printf 'Bearer %s' "$token"
}

# h_call <instance> <who> <method> <path> [body] [purpose] [content-type]
#
# Sends one request and leaves the status in H_CODE, the body in H_BODY, the
# response headers in H_HEADERS and the request id in H_RID. A path that
# starts with `/scim` or `/ferroehr` is taken as is; any other is below the
# openEHR base.
h_call() {
  local n="$1" who="$2" method="$3" path="$4" body="${5:-}" purpose="${6:-}"
  local type="${7:-application/json}"
  case "$path" in
    /scim*|/ferroehr*) ;;
    *) path="$HB$path" ;;
  esac
  local -a args=(-s -X "$method" -H "Authorization: $(h_auth "$who")"
    -H 'Accept: application/json' -H 'Prefer: return=representation'
    -D "$PROBE_TMP/h-headers" -o "$PROBE_TMP/h-body" -w '%{http_code}')
  [[ -n "$purpose" ]] && args+=(-H "$H_PURPOSE: $purpose")
  [[ "$purpose" = ETREAT ]] && args+=(-H "$H_REASON: $H_EMERGENCY_REASON")
  [[ -n "${H_IF_MATCH:-}" ]] && args+=(-H "If-Match: $H_IF_MATCH")
  [[ -n "${H_IF_NONE_MATCH:-}" ]] && args+=(-H "If-None-Match: $H_IF_NONE_MATCH")
  [[ -n "${H_LIFECYCLE:-}" ]] && args+=(-H "openehr-version: lifecycle_state.code_string=\"$H_LIFECYCLE\"")
  [[ -n "$body" ]] && args+=(-H "Content-Type: $type" --data-binary "$body")
  H_CODE="$(curl "${args[@]}" "$(h_base "$n")$path")"
  H_BODY="$(cat "$PROBE_TMP/h-body" 2>/dev/null)"
  H_HEADERS="$(tr -d '\r' < "$PROBE_TMP/h-headers" 2>/dev/null)"
  H_RID="$(grep -i '^x-request-id:' <<<"$H_HEADERS" | awk '{print $2}' | tail -1)"
}

# The versioned-object id an ETag or Location of the last call names.
h_vo() {
  grep -i '^etag:' <<<"$H_HEADERS" | sed -E 's/.*"([0-9a-f-]+)::.*/\1/' | tail -1
}

# The full version uid the ETag of the last call names.
h_version() {
  grep -i '^etag:' <<<"$H_HEADERS" | sed -E 's/^[^"]*"([^"]+)".*/\1/' | tail -1
}

# The refusal code a 403 of the last call carries.
h_refusal() { jq -r '.refusal // empty' <<<"$H_BODY" 2>/dev/null; }
# The login-binding code of the last answer: a binding refusal is no refusal of
# the access evaluator, so it carries no `refusal` member and opens `detail`
# (`refused-unbound: ...`).
h_binding_refusal() {
  local detail
  detail="$(jq -r '.detail // empty' <<<"$H_BODY" 2>/dev/null)"
  printf '%s' "${detail%%:*}"
}

# ── JSON ──────────────────────────────────────────────────────────────────────

# A DV_CODED_TEXT of `terminology` and `code`.
j_coded() {
  local terminology="$1" code="$2"
  jq -nc --arg t "$terminology" --arg c "$code" '{_type:"DV_CODED_TEXT",value:$c,
    defining_code:{_type:"CODE_PHRASE",terminology_id:{_type:"TERMINOLOGY_ID",value:$t},code_string:$c}}'
}

# A term of the draft openehr_access groups.
j_term() { local code="$1"; j_coded "$H_TERM" "$code"; }

# An access effect: a code of HL7 FHIR HL7_ConsentProvisionType.
j_effect() { local code="$1"; j_coded HL7_ConsentProvisionType "$code"; }

# A PARTY_REF to the party `id` of RM type `type`.
j_party() {
  local type="$1" id="$2"
  jq -nc --arg t "$type" --arg i "$id" \
    '{_type:"PARTY_REF",namespace:"demographic",type:$t,id:{_type:"HIER_OBJECT_ID",value:$i}}'
}

# A DV_INTERVAL<DV_DATE> from `lower` to `upper`, unbounded above when
# `upper` is empty.
j_dates() {
  local lower="$1" upper="${2-}"
  jq -nc --arg l "$lower" --arg u "${upper:-}" '{_type:"DV_INTERVAL",
    lower:{_type:"DV_DATE",value:$l},lower_unbounded:false,lower_included:true}
    + (if $u == "" then {upper_unbounded:true,upper_included:false}
       else {upper:{_type:"DV_DATE",value:$u},upper_unbounded:false,upper_included:true} end)'
}

# The date `days` days from today in UTC (negative for the past).
h_day() {
  local days="$1"
  [[ "$days" = -* ]] || days="+$days"
  if date -u -v+0d +%F >/dev/null 2>&1; then
    date -u -v"${days}"d +%F
  else
    date -u -d "${days} days" +%F
  fi
}

# A party of RM type `type` named `name` with an archetype of this family,
# with the extra members `extra` merged in.
j_named_party() {
  local type="$1" name="$2" extra="${3:-}"
  [[ -n "$extra" ]] || extra='{}'
  local arch
  arch="openEHR-DEMOGRAPHIC-${type}.hospital_$(tr '[:upper:]' '[:lower:]' <<<"$type").v1"
  jq -nc --arg t "$type" --arg n "$name" --arg a "$arch" --argjson x "$extra" '{_type:$t,
    archetype_node_id:$a,
    archetype_details:{_type:"ARCHETYPED",archetype_id:{_type:"ARCHETYPE_ID",value:$a},rm_version:"1.1.0"},
    name:{_type:"DV_TEXT",value:$n},
    identities:[{_type:"PARTY_IDENTITY",archetype_node_id:"at0001",name:{_type:"DV_TEXT",value:"name"},
      details:{_type:"ITEM_TREE",archetype_node_id:"at0002",name:{_type:"DV_TEXT",value:"name"},
        items:[{_type:"ELEMENT",archetype_node_id:"at0003",name:{_type:"DV_TEXT",value:"name"},
          value:{_type:"DV_TEXT",value:$n}}]}}]} + $x'
}

# A patient's PERSON named `name`, a woman born on 5 May 1975, in the patient
# template, whose paths the CDR reads a patient's name, birth date and sex at.
j_card_patient() {
  local name="$1"
  jq -nc --arg a "openEHR-DEMOGRAPHIC-PERSON.patient.v3" --arg n "$name" 'def text(v): {_type:"DV_TEXT",value:v};
    def element(id; n; v): {_type:"ELEMENT",archetype_node_id:id,name:text(n),value:v};
    {_type:"PERSON",archetype_node_id:$a,
     archetype_details:{_type:"ARCHETYPED",rm_version:"1.1.0",archetype_id:{_type:"ARCHETYPE_ID",value:$a},
       template_id:{_type:"TEMPLATE_ID",value:"\($a).0.0"}},
     name:text($n),
     details:{_type:"ITEM_TREE",archetype_node_id:"id2",name:text("Details"),items:[
       element("id4"; "Date of birth"; {_type:"DV_DATE",value:"1975-05-05"}),
       element("id5"; "Sex"; {_type:"DV_CODED_TEXT",value:"Female",
         defining_code:{_type:"CODE_PHRASE",terminology_id:{_type:"TERMINOLOGY_ID",value:"local"},code_string:"at11"}})]},
     identities:[{_type:"PARTY_IDENTITY",archetype_node_id:"id6",name:text("Legal name"),
       details:{_type:"ITEM_TREE",archetype_node_id:"id7",name:text("Name structure"),
         items:[element("id8"; "Full name"; text($n))]}}]}'
}

# A relationship carrying the care code `code`, a term of openehr_access,
# from `source` (of RM type `stype`) to the party `target` (of RM type
# `ttype`) over `validity`.
j_care() {
  local code="$1" stype="$2" source="$3" ttype="$4" target="$5" validity="$6"
  jq -nc --argjson k "$(j_term "$code")" --argjson s "$(j_party "$stype" "$source")" \
    --argjson t "$(j_party "$ttype" "$target")" --argjson v "$validity" '{_type:"PARTY_RELATIONSHIP",
    archetype_node_id:"openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.hospital_care.v1",
    name:{_type:"DV_TEXT",value:"care"},
    details:{_type:"ITEM_TREE",archetype_node_id:"at0002",name:{_type:"DV_TEXT",value:"details"},
      items:[{_type:"ELEMENT",archetype_node_id:"at0003",name:{_type:"DV_TEXT",value:"kind"},value:$k}]},
    time_validity:$v,source:$s,target:$t}'
}

# The healthcare provider the stack acts for (`[authz.party_binding.provider]`
# in docker-compose.yml), in whose care each care relationship is.
H_CARE_PROVIDER_ISSUER="urn:oid:2.999.7.9"
H_CARE_PROVIDER_ID="quickstart"

# A care relationship of its own (#6055), written with its end as one no
# relationship_validity entry covers must be (#6073): the PERSON `source` under the care
# of the party `target` of RM type `ttype` over `validity`, in the role ATND of
# HL7_ParticipationType, in the care of the stack's provider (draft access
# control package, Care Relationships).
j_care_of() {
  local source="$1" ttype="$2" target="$3" validity="$4"
  jq -nc --argjson k "$(j_term under_care_of)" --argjson r "$(j_term care_role)" \
    --argjson p "$(j_term provider)" --argjson role "$(j_coded HL7_ParticipationType ATND)" \
    --arg pi "$H_CARE_PROVIDER_ISSUER" --arg pid "$H_CARE_PROVIDER_ID" \
    --argjson s "$(j_party PERSON "$source")" --argjson t "$(j_party "$ttype" "$target")" \
    --argjson v "$validity" '{_type:"PARTY_RELATIONSHIP",
    archetype_node_id:"openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.hospital_care.v1",
    name:$k,
    details:{_type:"ITEM_TREE",archetype_node_id:"at0002",name:{_type:"DV_TEXT",value:"details"},
      items:[{_type:"ELEMENT",archetype_node_id:"at0003",name:$r,value:$role},
        {_type:"ELEMENT",archetype_node_id:"at0004",name:$p,
          value:{_type:"DV_IDENTIFIER",issuer:$pi,id:$pid,type:"ORGANISATION"}}]},
    time_validity:$v,source:$s,target:$t}'
}

# A representation of its own (#6079): the PERSON `source` represents the
# PERSON `target` over `validity`, on the basis RESPRSN of HL7_RoleCode, for
# the stack's provider (draft access control package, "A representation is").
j_represents() {
  local source="$1" target="$2" validity="$3"
  jq -nc --argjson k "$(j_term represents)" --argjson b "$(j_term basis)" \
    --argjson p "$(j_term provider)" --argjson basis "$(j_coded HL7_RoleCode RESPRSN)" \
    --arg pi "$H_CARE_PROVIDER_ISSUER" --arg pid "$H_CARE_PROVIDER_ID" \
    --argjson s "$(j_party PERSON "$source")" --argjson t "$(j_party PERSON "$target")" \
    --argjson v "$validity" '{_type:"PARTY_RELATIONSHIP",
    archetype_node_id:"openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.hospital_representation.v1",
    name:$k,
    details:{_type:"ITEM_TREE",archetype_node_id:"at0002",name:{_type:"DV_TEXT",value:"details"},
      items:[{_type:"ELEMENT",archetype_node_id:"at0003",name:$b,value:$basis},
        {_type:"ELEMENT",archetype_node_id:"at0004",name:$p,
          value:{_type:"DV_IDENTIFIER",issuer:$pi,id:$pid,type:"ORGANISATION"}}]},
    time_validity:$v,source:$s,target:$t}'
}

# A credentials element named by the code `name` holding `value`.
j_qualifier() {
  local name="$1" value="$2"
  jq -nc --argjson n "$(j_term "$name")" --argjson v "$value" \
    '{_type:"ELEMENT",archetype_node_id:"at0040",name:$n,value:$v}'
}

# The operation element of a capability granting `operation`.
j_operation() {
  local operation="$1"
  jq -nc --argjson v "$(j_term "$operation")" \
    '{_type:"ELEMENT",archetype_node_id:"at0022",name:{_type:"DV_TEXT",value:"operation"},value:$v}'
}

# A CAPABILITY holding the credentials elements given as JSON arguments.
j_capability() {
  local items
  items="$(printf '%s\n' "$@" | jq -sc '.')"
  jq -nc --argjson i "$items" '{_type:"CAPABILITY",archetype_node_id:"at0020",
    name:{_type:"DV_TEXT",value:"grant"},
    credentials:{_type:"ITEM_TREE",archetype_node_id:"at0021",name:{_type:"DV_TEXT",value:"terms"},items:$i}}'
}

# A ROLE named `name` the party `performer` of RM type `ptype` performs,
# holding the capabilities given as JSON arguments.
j_role() {
  local name="$1" ptype="$2" performer="$3"
  shift 3
  local caps
  caps="$(printf '%s\n' "$@" | jq -sc '.')"
  j_named_party ROLE "$name" "$(jq -nc --argjson p "$(j_party "$ptype" "$performer")" \
    --argjson c "$caps" '{performer:$p,capabilities:$c}')"
}

# ── Setting the hospital up ───────────────────────────────────────────────────

# The ids the setup records, by name: realm subjects, PERSONs, parties, EHRs
# and compositions. Bash 3 has no associative arrays, so each is a variable
# `HV_<name>`.
hv() { local var="HV_$1"; printf '%s' "${!var:-}"; }
hv_set() { local name="$1" value="$2"; printf -v "HV_$name" '%s' "$value"; }

# Fails the running probe with what the last call answered, and the lines
# both instances logged for its request id: a `401` names no reason in its
# body, and the instance's log line is where the reason is (#5673).
h_fail_call() {
  local probe_id="$1" detail="${2-}"
  probe_fail "$probe_id" "$H_CODE ${H_BODY:0:400}" "${detail:-request id $H_RID}"
  h_request_log "$H_RID"
}

# Prints each instance's log lines that carry the request id `rid`; the
# request log's span names it on every line written while serving it.
h_request_log() {
  local rid="$1" service lines found=0
  [[ -n "$rid" ]] || return 0
  for service in ferroehr ferroehr-2; do
    lines="$(hdc logs --no-color "$service" 2>&1 | grep -F -- "$rid" | tail -n 20 | sed 's/^/        /')"
    [[ -n "$lines" ]] || continue
    found=1
    echo "      log of $service:"
    echo "$lines"
  done
  [[ "$found" -eq 0 ]] || return 0
  # A silent log is evidence too: say so, and show where each log stands.
  echo "      no log line of either instance names request id $rid; each log ends:"
  for service in ferroehr ferroehr-2; do
    hdc logs --no-color --tail 5 "$service" 2>&1 | sed 's/^/        /'
  done
}

# Fails the running probe unless the last call answered `want`, with the
# instances' lines for its request id.
h_assert_code() {
  local want="$1" what="$2"
  [[ "$H_CODE" = "$want" ]] && return 0
  probe_fail "$want" "$H_CODE" "$what"
  h_request_log "$H_RID"
}

# Prints the last lines of each instance's log, for an instance that would
# not come up.
h_boot_log() {
  local service
  for service in ferroehr ferroehr-2; do
    echo "      log of $service:"
    hdc logs --no-color --tail 40 "$service" 2>&1 | sed 's/^/        /'
  done
}

# The SCIM client's later grants, an administrator's writes through the
# Demographic API (`ferroehr party-binding grant` is the first grant only,
# under the shipped grant ROLE, whose text elements are `id9`): its
# `scim_provision` capability gains the role ceiling, the clinical roles of
# the hospital's role code system its Users may perform (#5625), and its AGENT
# a ROLE granting `write_care_relationship` for care-team Groups (#5617) of
# the stack's provider, the one its `provider` element names (#6073). The
# AGENT and the ROLE are the ones the compose one-shot's report names; the
# AGENT is recorded as HV_scim_agent.
h_scim_client_grants() {
  local report agent role version body
  report="$(hdc logs --no-color ferroehr-grant-ferrosmart 2>&1)"
  agent="$(grep -oE '"agent": "[0-9a-f-]{36}"' <<<"$report" | sed -n 1p | grep -oE '[0-9a-f-]{36}')"
  role="$(grep -oE '"role": "[0-9a-f-]{36}"' <<<"$report" | sed -n 1p | grep -oE '[0-9a-f-]{36}')"
  if [[ -z "$agent" || -z "$role" ]]; then
    H_CODE=none H_BODY="the grant report names no AGENT and ROLE: ${report:0:300}" H_RID=""
    return 1
  fi
  hv_set scim_agent "$agent"
  h_call 1 admin GET "/demographic/role/$role"
  version="$(jq -r '.uid.value // empty' <<<"$H_BODY")"
  [[ -n "$version" ]] || return 1
  body="$(jq -c \
    --argjson t "$(j_qualifier role_terminology "$(jq -nc --arg v "$H_ROLES" '{_type:"DV_TEXT",value:$v}')")" \
    --argjson c "$(j_qualifier role "$(jq -nc '{_type:"DV_TEXT",value:"CLINICIAN"}')")" \
    --argjson n "$(j_qualifier role "$(jq -nc '{_type:"DV_TEXT",value:"NURSE"}')")" \
    'del(.uid) | .capabilities[0].credentials.items += ([$t, $c, $n] | map(.archetype_node_id = "id9"))' \
    <<<"$H_BODY")"
  H_IF_MATCH="\"$version\"" h_call 1 admin PUT "/demographic/role/$version" "$body"
  [[ "$H_CODE" = 200 || "$H_CODE" = 204 ]] || return 1
  h_party scim_care_role role "$(j_role "SCIM client care teams" AGENT "$agent" \
    "$(j_capability "$(j_operation write_care_relationship)" "$(j_qualifier provider \
      "$(jq -nc --arg i "$H_CARE_PROVIDER_ISSUER" --arg p "$H_CARE_PROVIDER_ID" \
        '{_type:"DV_IDENTIFIER",issuer:$i,id:$p}')")")")"
}

# The hospital, the ORGANISATION carrying the stack's provider identifier,
# recorded as HV_hospital; the SCIM client acts for it, so a care-team Group
# it creates belongs to that provider (#6073).
h_hospital() {
  h_party hospital organisation "$(j_named_party ORGANISATION "Sint Example Ziekenhuis" \
    "$(jq -nc --arg i "$H_CARE_PROVIDER_ISSUER" --arg p "$H_CARE_PROVIDER_ID" \
      '{details:{_type:"ITEM_TREE",archetype_node_id:"at0001",name:{_type:"DV_TEXT",value:"details"},
        items:[{_type:"ELEMENT",archetype_node_id:"at0002",name:{_type:"DV_TEXT",value:"provider"},
          value:{_type:"DV_IDENTIFIER",issuer:$i,id:$p,type:"healthcare-provider"}}]}}')")" \
    || return 1
  h_relate 1 admin agent "$(hv scim_agent)" \
    "[$(j_care acts_for AGENT "$(hv scim_agent)" ORGANISATION "$(hv hospital)" "$(j_dates "$(h_day -365)")")]"
}

# A SCIM User for the provider's user `user`, through instance `n`, with the
# hospital roles that follow; records the PERSON as HV_person_<user>.
scim_user() {
  local n="$1" user="$2" formatted="$3" roles
  shift 3
  roles="$(printf '%s\n' "$@" | jq -Rnc '[inputs | select(length > 0) | {value: .}]')"
  h_call "$n" scim POST /scim/v2/Users "$(jq -nc --arg u "$user" --arg f "$formatted" \
    --arg k "$(hv "sub_$user")" --argjson r "$roles" '{schemas:["urn:ietf:params:scim:schemas:core:2.0:User",
      "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:User"],userName:$u,name:{formatted:$f},roles:$r,
      "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:User":{loginIdentifier:$k}}')" "" \
    application/scim+json
  hv_set "person_$user" "$(jq -r '.id // empty' <<<"$H_BODY")"
  [[ "$H_CODE" = 201 ]]
}

# Creates a demographic party of `kind` (person, group, organisation, agent,
# role) from `body` as the administrator; records its id as HV_<name>.
h_party() {
  local name="$1" kind="$2" body="$3"
  h_call 1 admin POST "/demographic/$kind" "$body"
  hv_set "$name" "$(h_vo)"
  [[ "$H_CODE" = 201 ]]
}

# Adds the relationships `rels` (a JSON array) to the party `id` of `kind`
# through instance `n` as `who`, over its current version.
h_relate() {
  local n="$1" who="$2" kind="$3" id="$4" rels="$5" body version
  h_call "$n" admin GET "/demographic/$kind/$id"
  version="$(jq -r '.uid.value' <<<"$H_BODY")"
  body="$(jq -c --argjson r "$rels" 'del(.uid) | .relationships = ((.relationships // []) + $r)' <<<"$H_BODY")"
  H_IF_MATCH="\"$version\"" h_call "$n" "$who" PUT "/demographic/$kind/$version" "$body"
  [[ "$H_CODE" = 200 || "$H_CODE" = 204 ]]
}

# Writes the care relationship `body`, a PARTY_RELATIONSHIP of its own,
# through instance `n` as `who`; records its container as HV_<name>.
h_care() {
  local name="$1" n="$2" who="$3" body="$4"
  h_call "$n" "$who" POST "$HX/demographic/party_relationship" "$body"
  hv_set "$name" "$(h_vo)"
  [[ "$H_CODE" = 201 ]]
}

# Commits a version of the care relationship HV_<name> over `validity`, its
# time_validity, through instance `n` as `who`: an admission's end or a
# readmission.
h_care_validity() {
  local name="$1" n="$2" who="$3" validity="$4" body version
  h_call "$n" admin GET "$HX/demographic/versioned_party_relationship/$(hv "$name")/revision_history"
  version="$(jq -r '.items[-1].version_id.value' <<<"$H_BODY")"
  h_call "$n" admin GET "$HX/demographic/versioned_party_relationship/$(hv "$name")/version/$version"
  body="$(jq -c --argjson v "$validity" '.data | del(.uid) | .time_validity = $v' <<<"$H_BODY")"
  H_IF_MATCH="\"$version\"" h_call "$n" "$who" PUT \
    "$HX/demographic/party_relationship/$version" "$body"
  [[ "$H_CODE" = 200 || "$H_CODE" = 204 ]]
}

# Declares the EHR subject reference `id` under `namespace` on the PERSON
# `person` through instance `n` as `who`: a record_subject element of its
# details, coded in the probe's terminology ($H_TERM), as the registering system writes it (#5634).
# The element takes the node its template gives record_subject: `id36` in
# openEHR-DEMOGRAPHIC-PERSON.patient.v2 and v3, `at0010` in an ADL 1.4 tree.
h_declare_subject() {
  local n="$1" who="$2" person="$3" namespace="$4" id="$5" body version element node
  h_call "$n" admin GET "/demographic/person/$person"
  version="$(jq -r '.uid.value' <<<"$H_BODY")"
  node="at0010"
  [[ "$(jq -r '.archetype_details.template_id.value // empty' <<<"$H_BODY")" == openEHR-DEMOGRAPHIC-PERSON.patient.v[23]* ]] \
    && node="id36"
  element="$(jq -nc --argjson k "$(j_term record_subject)" --arg ns "$namespace" --arg id "$id" --arg node "$node" \
    '{_type:"ELEMENT",archetype_node_id:$node,name:$k,
      value:{_type:"DV_IDENTIFIER",issuer:$ns,id:$id,type:"PI"}}')"
  body="$(jq -c --argjson e "$element" 'del(.uid)
    | .details = ((.details // {_type:"ITEM_TREE",archetype_node_id:"at0009",
        name:{_type:"DV_TEXT",value:"details"}}) | .items = ((.items // []) + [$e]))' <<<"$H_BODY")"
  H_IF_MATCH="\"$version\"" h_call "$n" "$who" PUT "/demographic/person/$version" "$body"
  [[ "$H_CODE" = 200 || "$H_CODE" = 204 ]]
}

# The templates of the record, each a vendored OPT, by the role it plays.
H_OPTS="corpus/fixtures/service/knowledge/opt"
H_T_ENCOUNTER="minimal_evaluation.en.v1"
H_T_VITALS="Vital Signs Encounter (Composition)"
H_T_MENTAL="RIPPLE - Clinical Notes.v1"
H_T_HIV="IDCR - Laboratory Test Report.v0"
H_T_LAB="minimal_observation.en.v1"
H_T_DIAGNOSIS="IDCR - Problem List.v1"

# An EHR whose EHR_STATUS names the PERSON `person` as its subject; records
# the EHR as HV_ehr_<name>.
h_ehr() {
  local name="$1" person="$2"
  hs_subject_pending="$person"
  h_call 1 admin POST /ehr "$(jq -nc --argjson s "$(j_party PERSON "$person")" '{_type:"EHR_STATUS",
    archetype_node_id:"openEHR-EHR-EHR_STATUS.generic.v1",name:{_type:"DV_TEXT",value:"EHR status"},
    archetype_details:{_type:"ARCHETYPED",rm_version:"1.1.0",
      archetype_id:{_type:"ARCHETYPE_ID",value:"openEHR-EHR-EHR_STATUS.generic.v1"}},
    subject:{_type:"PARTY_SELF",external_ref:$s},is_queryable:true,is_modifiable:true}')"
  hv_set "ehr_$name" "$(jq -r '.ehr_id.value // empty' <<<"$H_BODY")"
  # FerroSMART's picker finds the EHR by its subject's id.
  [[ -n "$(hv "ehr_$name")" ]] && hs_subject "$(hv "ehr_$name")" "$hs_subject_pending"
  [[ "$H_CODE" = 201 ]]
}

# The example composition of the template `template`, as the server makes it.
h_example() {
  local template="$1" level="${2:-required}"
  curl -s -u "$BASIC" -H 'Accept: application/json' \
    "$H1$HB/definition/template/adl1.4/$(jq -rn --arg t "$template" '$t|@uri')/example?detail_level=$level"
}

# The placeholder composer naming the professional `who` (`p:<user>`) by the
# `iss` and `sub` of their token, which the server fills with the
# professional's PARTY_IDENTIFIED (#6130).
h_placeholder() {
  local claims
  claims="$(hs_person_token "${1#p:}" | cut -d. -f2 | tr '_-' '/+')"
  while (( ${#claims} % 4 )); do claims+="="; done
  base64 -d <<<"$claims" 2>/dev/null \
    | jq -c '{_type:"PARTY_IDENTIFIED",identifiers:[{_type:"DV_IDENTIFIER",issuer:.iss,id:.sub}]}'
}

# The composition `body` as `who` commits it: a professional names themself
# as its composer through the placeholder (#6130).
h_composed() {
  local who="$1" body="$2"
  case "$who" in
    p:*) jq -c --argjson c "$(h_placeholder "$who")" '.composer = $c' <<<"$body" ;;
    *) printf '%s' "$body" ;;
  esac
}

# Commits the example of `template` into the EHR `ehr` through instance `n`
# as `who`, declaring `purpose`; records the composition as HV_<name>.
h_commit() {
  local name="$1" n="$2" who="$3" ehr="$4" template="$5" purpose="${6:-TREAT}"
  h_call "$n" "$who" POST "/ehr/$ehr/composition" "$(h_composed "$who" "$(h_example "$template")")" "$purpose"
  hv_set "$name" "$(h_vo)"
  [[ "$H_CODE" = 201 ]]
}

# A client AGENT carrying `client` under FerroSMART's issuer (or the one
# H_CLIENT_ISSUER names), acting
# for the ORGANISATION `org`, with a ROLE holding the capabilities given
# after; records the AGENT as HV_<name>.
h_client() {
  local name="$1" client="$2" org="$3"
  shift 3
  h_party "$name" agent "$(j_named_party AGENT "$client" "$(jq -nc --arg c "$client" --arg i "${H_CLIENT_ISSUER:-$HS_ISSUER}" \
    '{details:{_type:"ITEM_TREE",archetype_node_id:"at0010",name:{_type:"DV_TEXT",value:"details"},
      items:[{_type:"ELEMENT",archetype_node_id:"at0011",name:{_type:"DV_CODED_TEXT",value:"client_id",
        defining_code:{_type:"CODE_PHRASE",terminology_id:{_type:"TERMINOLOGY_ID",value:"openehr_access"},code_string:"client_id"}},
        value:{_type:"DV_IDENTIFIER",issuer:$i,id:$c,type:"client_id"}}]}}')")" || return 1
  h_relate 1 admin agent "$(hv "$name")" \
    "[$(j_care acts_for AGENT "$(hv "$name")" ORGANISATION "$org" "$(j_dates "$(h_day -365)")")]" || return 1
  h_party "${name}_role" role "$(j_role "$client grants" AGENT "$(hv "$name")" "$@")"
}

# The ROLE the PERSON of `user` performs, its name coded `code` in the
# hospital's role code system: the controller rules clear and limit a caller by
# the roles it performs (#5621). Records it as HV_role_<user>.
h_facts_role() {
  local user="$1" code="$2"
  h_party "role_$user" role "$(j_named_party ROLE "$user $code" "$(jq -nc \
    --argjson p "$(j_party PERSON "$(hv "person_$user")")" --argjson n "$(j_role_code "$code")" \
    '{performer:$p,name:$n}')")"
}

# A PERSON named `name` who signs in as the provider's user `user`, with no
# SCIM User: Dr. Jansen's PERSON as SCIM made it, its login identifier the
# user's FerroSMART subject; records it as HV_<key>.
h_patient_person() {
  local key="$1" name="$2" user="$3"
  h_call 1 admin GET "/demographic/person/$(hv person_anna)"
  h_party "$key" person "$(jq -c --arg i "$HS_LOGIN_ISSUER" --arg s "$(hv "sub_$user")" --arg n "$name" \
    'del(.uid) | del(.relationships)
    | .name.value = $n
    | .details.items = [.details.items[0] | .value = {_type:"DV_IDENTIFIER",issuer:$i,id:$s,type:"login"}]
    | .identities[0].details.items[0].value.value = $n' <<<"$H_BODY")"
}

# A patient's PERSON named `name` in the patient template, its login
# identifier the provider's user `user`'s FerroSMART subject, so the binding
# keys it and its details can declare a record_subject (#5634); records it
# as HV_<key>.
h_patient_template_person() {
  local key="$1" name="$2" user="$3"
  h_template_person "$key" "$name" "$(jq -nc --arg i "$HS_LOGIN_ISSUER" --arg s "$(hv "sub_$user")" \
    '{_type:"ELEMENT",archetype_node_id:"id3",name:{_type:"DV_TEXT",value:"Patient identifier"},
      value:{_type:"DV_IDENTIFIER",issuer:$i,id:$s,type:"login"}}')"
}

# A PERSON named `name` in the patient template with the one ELEMENT `detail`
# in its details; records it as HV_<key>.
h_template_person() {
  local key="$1" name="$2" detail="$3" archetype="openEHR-DEMOGRAPHIC-PERSON.patient.v3"
  h_party "$key" person "$(jq -nc --arg a "$archetype" --arg n "$name" --argjson d "$detail" 'def text(v): {_type:"DV_TEXT",value:v};
    {_type:"PERSON",archetype_node_id:$a,
     archetype_details:{_type:"ARCHETYPED",rm_version:"1.1.0",archetype_id:{_type:"ARCHETYPE_ID",value:$a},
       template_id:{_type:"TEMPLATE_ID",value:"openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0"}},
     name:text($n),
     details:{_type:"ITEM_TREE",archetype_node_id:"id2",name:text("Details"),items:[$d]},
     identities:[{_type:"PARTY_IDENTITY",archetype_node_id:"id6",name:text("Legal name"),
       details:{_type:"ITEM_TREE",archetype_node_id:"id7",name:text("Name structure"),
         items:[{_type:"ELEMENT",archetype_node_id:"id8",name:text("Full name"),value:text($n)}]}}]}')"
}

# Creates the people, the parties, the record and the controller's policy;
# each step that does not hold fails the setup probe with what it answered.
hospital_setup() {
  local user
  for user in CLINICIAN NURSE EMERGENCY ADMIN PATIENT; do hs_role "$user"; done
  hs_user anna Anna Jansen CLINICIAN
  hs_user bram Bram "de Vries" NURSE
  hs_user carla Carla Smit CLINICIAN
  hs_user dirk Dirk Bakker CLINICIAN EMERGENCY
  hs_user gina Gina Mulder NURSE
  hs_user hans Hans Hoekstra ADMIN
  hs_user controller Ferro EHR ADMIN
  hs_user eva Eva Visser PATIENT
  hs_user frank Frank Visser PATIENT
  for user in anna bram carla dirk gina hans controller eva frank; do
    [[ -n "$(hv "sub_$user")" ]] || probe_fail "a user $user at the $HS_UPSTREAM upstream" "no subject"
  done
  h_scim_client_grants || h_fail_call "the SCIM client's role ceiling and care-team grant"
  # SCIM through both instances: the client's view must be one deployment.
  # The SCIM client is the role authority: the clinical role a professional
  # reaches the record under (j_rules) is a role of their User.
  scim_user 1 anna "Dr. Anna Jansen" CLINICIAN || h_fail_call "SCIM creates anna"
  scim_user 2 bram "Bram de Vries" NURSE || h_fail_call "SCIM creates bram"
  scim_user 1 carla "Dr. Carla Smit" CLINICIAN || h_fail_call "SCIM creates carla"
  scim_user 2 dirk "Dr. Dirk Bakker" CLINICIAN || h_fail_call "SCIM creates dirk"
  scim_user 1 gina "Gina Mulder" NURSE || h_fail_call "SCIM creates gina"
  scim_user 2 hans "Hans Hoekstra" || h_fail_call "SCIM creates hans"
  scim_user 1 controller "Ferro EHR" || h_fail_call "SCIM creates the controller's administrator"

  h_party cardiology group "$(j_named_party GROUP Cardiology)" || h_fail_call "the Cardiology team"
  h_party ward3 group "$(j_named_party GROUP "Ward 3")" || h_fail_call "the Ward 3 team"
  h_party psychiatry group "$(j_named_party GROUP Psychiatry)" || h_fail_call "the Psychiatry team"
  h_party region group "$(j_named_party GROUP "Regional health network")" || h_fail_call "the regional GROUP"
  h_hospital || h_fail_call "the controller, which the SCIM client acts for"
  local org
  for org in lab_org member_org outside_org; do
    h_party "$org" organisation "$(j_named_party ORGANISATION "$org")" || h_fail_call "the $org"
  done
  for org in lab_org member_org; do
    h_relate 1 admin organisation "$(hv "$org")" \
      "[$(j_care member_of ORGANISATION "$(hv "$org")" GROUP "$(hv region)" "$(j_dates "$(h_day -365)")")]" \
      || h_fail_call "the $org joins the regional GROUP"
  done

  # The roles the callers perform, on their ROLEs, and their care teams, in
  # their PERSONs, written by the administrator. What a role may read or
  # declare is the controller's rules, in the ACCESS_POLICY (j_policy).
  h_facts_role anna PHYSICIAN || h_fail_call "Dr. Jansen's role"
  h_facts_role bram NURSE || h_fail_call "Nurse de Vries's role"
  h_facts_role carla PSYCHIATRIST || h_fail_call "Dr. Smit's role"
  h_facts_role dirk EMERGENCY_PHYSICIAN || h_fail_call "Dr. Bakker's role"
  h_facts_role gina NURSE || h_fail_call "Gina's role"
  # The controller's administrator, the provider's controller user, writes the
  # policy; the policy route asks for its own grant.
  h_party role_controller_policy role "$(j_role "controller administrator" PERSON "$(hv person_controller)" \
    "$(j_capability "$(j_operation write_access_policy)")")" || h_fail_call "the controller's policy grant"
  local since
  since="$(j_dates "$(h_day -30)")"
  h_relate 2 admin person "$(hv person_anna)" \
    "[$(j_care member_of PERSON "$(hv person_anna)" GROUP "$(hv cardiology)" "$since")]" \
    || h_fail_call "Dr. Jansen joins Cardiology"
  h_relate 1 admin person "$(hv person_bram)" \
    "[$(j_care member_of PERSON "$(hv person_bram)" GROUP "$(hv ward3)" "$since")]" \
    || h_fail_call "Nurse de Vries joins Ward 3"
  h_relate 2 admin person "$(hv person_gina)" \
    "[$(j_care member_of PERSON "$(hv person_gina)" GROUP "$(hv ward3)" "$since")]" \
    || h_fail_call "Gina joins Ward 3"
  h_relate 1 admin person "$(hv person_carla)" \
    "[$(j_care member_of PERSON "$(hv person_carla)" GROUP "$(hv psychiatry)" "$since")]" \
    || h_fail_call "Dr. Smit joins Psychiatry"

  # The system clients: the lab acts for the lab, a member of the region;
  # the HIE client for a member provider; the other for a provider outside;
  # the access service for the member provider too.
  # The lab writes its own template alone by a controller rule (j_rules,
  # #5624), never by its grant.
  local query
  query="$(j_operation query_system_wide)"
  h_client lab lab-system "$(hv lab_org)" "$(j_capability "$query")" \
    "$(j_capability "$(j_operation commit_composition)" \
      "$(j_qualifier origin "$(jq -nc '{_type:"DV_TEXT",value:"relay"}')")" \
      "$(j_qualifier professional_identifier_issuer \
        "$(jq -nc '{_type:"DV_TEXT",value:"urn:oid:2.999.7.9"}')")" \
      "$(jq -nc --argjson n "$(j_term facility)" --argjson i "$(j_term issuer)" \
        --argjson d "$(j_term identifier)" '{_type:"CLUSTER",archetype_node_id:"at0041",name:$n,
        items:[{_type:"ELEMENT",archetype_node_id:"at0042",name:$i,value:{_type:"DV_TEXT",value:"urn:oid:2.999.7.9"}},
          {_type:"ELEMENT",archetype_node_id:"at0043",name:$d,value:{_type:"DV_TEXT",value:"lab-1"}}]}')")" \
    || h_fail_call "the lab system client"
  h_client hie hie-member "$(hv member_org)" "$(j_capability "$query")" \
    || h_fail_call "the regional HIE client"
  h_client outside hie-outside "$(hv outside_org)" "$(j_capability "$query")" \
    || h_fail_call "the client outside the region"
  h_client access access-service "$(hv member_org)" \
    "$(j_capability "$query")" "$(j_capability "$(j_operation access_service)")" \
    || h_fail_call "the access service"

  # The patients: Eva under the care of three teams since ten days ago,
  # Frank her representative, Gina a patient too, and Piet, anybody else.
  h_patient_person person_eva "Eva Visser" eva || h_fail_call "Eva's PERSON"
  h_party person_piet person "$(j_named_party PERSON "Piet Jansen")" || h_fail_call "Piet's PERSON"
  local admitted team
  admitted="$(j_dates "$(h_day -10)" "$(h_day 30)")"
  for team in cardiology ward3 psychiatry; do
    h_care "care_eva_$team" 2 admin "$(j_care_of "$(hv person_eva)" GROUP "$(hv "$team")" \
      "$admitted")" || h_fail_call "Eva's admission to $team"
  done
  h_patient_person person_frank "Frank Visser" frank || h_fail_call "Frank's PERSON"
  h_care representation_frank 1 admin "$(j_represents "$(hv person_frank)" "$(hv person_eva)" \
    "$(j_dates "$(h_day -365)")")" || h_fail_call "Frank represents Eva"

  h_ehr eva "$(hv person_eva)" || h_fail_call "Eva's EHR"
  h_ehr gina "$(hv person_gina)" || h_fail_call "Gina's EHR"
  h_ehr piet "$(hv person_piet)" || h_fail_call "Piet's EHR"
  # Three patients under psychiatry for the viewer's record pages (#8060): one whose
  # EHR is not queryable, one who objected to research and one whose record is
  # under a restriction of processing. h_marks sets the marks.
  local marked
  for marked in unqueryable objecting restricted; do
    h_party "person_$marked" person "$(j_card_patient "Synthetic $marked")" || h_fail_call "the PERSON $marked"
    h_care "care_${marked}_psychiatry" 1 admin "$(j_care_of "$(hv "person_$marked")" GROUP "$(hv psychiatry)" "$admitted")" \
      || h_fail_call "the admission of $marked to Psychiatry"
    h_ehr "$marked" "$(hv "person_$marked")" || h_fail_call "the EHR $marked"
  done
  # Two with a second name (#8282): one whose legal name a Dutch purpose marks,
  # and one of whose names none is marked.
  local named legal
  for named in dutch:"Wettelijke naam" several:Roepnaam; do
    legal="${named#*:}"
    named="${named%%:*}"
    h_party "person_$named" person "$(j_card_patient "Synthetic $named" | jq -c --arg p "$legal" 'del(.details)
      | .identities[0].name.value = $p
      | .identities = [(.identities[0] | .name.value = "Meisjesnaam"
          | .details.items[0].value.value = "Synthetic maiden"), .identities[0]]')" || h_fail_call "the PERSON $named"
    h_care "care_${named}_psychiatry" 1 admin "$(j_care_of "$(hv "person_$named")" GROUP "$(hv psychiatry)" "$admitted")" \
      || h_fail_call "the admission of $named to Psychiatry"
    h_ehr "$named" "$(hv "person_$named")" || h_fail_call "the EHR $named"
  done
  # Three more for the queries the viewer writes (#8233): one of 30 and one of
  # 80 years for its cohort, and one for its builder.
  local patient years
  for patient in young:30 old:80 built:50; do
    years="${patient#*:}"
    patient="${patient%:*}"
    h_template_person "person_$patient" "Synthetic $patient" "$(jq -nc --arg b "$(h_day "-$((years * 366))")" \
      '{_type:"ELEMENT",archetype_node_id:"id4",name:{_type:"DV_TEXT",value:"Date of birth"},
        value:{_type:"DV_DATE",value:$b}}')" || h_fail_call "the PERSON $patient"
    h_care "care_${patient}_psychiatry" 1 admin "$(j_care_of "$(hv "person_$patient")" GROUP "$(hv psychiatry)" "$admitted")" \
      || h_fail_call "the admission of $patient to Psychiatry"
    h_ehr "$patient" "$(hv "person_$patient")" || h_fail_call "the EHR $patient"
  done

  local file
  for file in "$H_T_ENCOUNTER" "$H_T_VITALS" "$H_T_MENTAL" "$H_T_HIV" "$H_T_LAB" "$H_T_DIAGNOSIS"; do
    case "$file" in
      minimal_evaluation.en.v1) file=minimal_evaluation ;;
      minimal_observation.en.v1) file=minimal_observation ;;
      *) ;;
    esac
    h_call 1 admin POST /definition/template/adl1.4 "@$H_OPTS/$file.opt" "" application/xml
    [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the template $file"
  done

  # The record, each part committed by the professional who wrote it.
  local eva gina piet
  eva="$(hv ehr_eva)"
  gina="$(hv ehr_gina)"
  piet="$(hv ehr_piet)"
  h_commit c_encounter 1 p:anna "$eva" "$H_T_ENCOUNTER" || h_fail_call "the cardiology encounter"
  h_commit c_vitals 2 p:bram "$eva" "$H_T_VITALS" || h_fail_call "the vital signs"
  h_commit c_mental 1 p:carla "$eva" "$H_T_MENTAL" || h_fail_call "the mental-health note"
  h_commit c_hiv 2 p:anna "$eva" "$H_T_HIV" || h_fail_call "the HIV result"
  h_commit c_diagnosis 1 p:anna "$eva" "$H_T_DIAGNOSIS" || h_fail_call "the diagnosis"
  h_commit c_gina 2 p:anna "$gina" "$H_T_VITALS" || h_fail_call "Gina's vital signs"
  h_commit c_piet 1 p:anna "$piet" "$H_T_VITALS" || h_fail_call "Piet's vital signs"
  for marked in unqueryable objecting restricted; do
    h_commit "c_$marked" 1 p:carla "$(hv "ehr_$marked")" "$H_T_VITALS" || h_fail_call "the vital signs of $marked"
  done
  h_marks
}

# Marks the three EHRs of the viewer's record pages (#8060), each after its
# composition is in: EHR_STATUS.is_queryable false, an objection to research,
# and a restriction of processing (GDPR Art. 18(1)(a)).
h_marks() {
  local ehr version
  ehr="$(hv ehr_unqueryable)"
  h_call 1 admin GET "/ehr/$ehr/ehr_status"
  version="$(jq -r '.uid.value // empty' <<<"$H_BODY")"
  H_IF_MATCH="\"$version\"" h_call 1 admin PUT "/ehr/$ehr/ehr_status" \
    "$(jq -c 'del(.uid) | .is_queryable = false' <<<"$H_BODY")"
  [[ "$H_CODE" = 200 || "$H_CODE" = 204 ]] || h_fail_call "the EHR that is not queryable"
  h_call 1 admin POST "$HX/admin/research-objection" \
    "$(jq -nc --arg e "$(hv ehr_objecting)" '{ehr_id:$e,objected:true}')"
  [[ "$H_CODE" = 204 ]] || h_fail_call "the objection to research"
  h_call 1 admin POST "$HX/admin/restriction" \
    "$(jq -nc --arg e "$(hv ehr_restricted)" '{ehr_id:$e,ground:"gdpr-18-1-a"}')"
  [[ "$H_CODE" = 204 ]] || h_fail_call "the restriction of processing"
}

# ── The controller's policy and Eva's directives ──────────────────────────────

# A sensitivity of the HL7 v3 Confidentiality codes.
j_sensitivity() { local code="$1"; j_coded HL7_Confidentiality "$code"; }
# A role of the hospital's role code system.
j_role_code() { local code="$1"; j_coded "$H_ROLES" "$code"; }

# A controller rule (`ACCESS_POLICY.rules`, #5621) named `name`, of `effect`
# (HL7_ConsentProvisionType), with the directive members `members`.
j_rule() {
  local name="$1" effect="$2" members="$3"
  jq -nc --arg n "$name" --argjson k "$(j_term controller_rule)" --argjson e "$(j_effect "$effect")" \
    --argjson m "$members" '{_type:"ACCESS_DIRECTIVE",name:{_type:"DV_TEXT",value:$n},
    archetype_node_id:"at0004",kind:$k,effect:$e,emergency_override:false} + $m'
}

# The controller's rules: a professional reaches the record under a clinical
# role of their SCIM User alone; physicians and psychiatrists are cleared for
# the restricted (R) HIV results and psychiatrists alone for the very
# restricted (V) mental-health notes; an emergency purpose is declared under
# the emergency justification alone (j_policy); a nurse does not record a diagnosis; and, with the lab
# system's AGENT `lab` given, the lab writes its own template alone.
j_rules() {
  local lab="${1:-}" physician psychiatrist rules
  physician="$(jq -nc --argjson c "$(j_role_code PHYSICIAN)" '{_type:"ACCESS_ACTOR_SCOPE",role:$c}')"
  psychiatrist="$(jq -nc --argjson c "$(j_role_code PSYCHIATRIST)" '{_type:"ACCESS_ACTOR_SCOPE",role:$c}')"
  rules="$(jq -nc \
    --argjson cleared_r "$(j_rule "Physicians read HIV results" permit "$(jq -nc --argjson a "$physician" \
      --argjson p "$psychiatrist" --argjson s "$(j_sensitivity R)" \
      '{applies_to:[$a,$p],data:[{_type:"ACCESS_DATA_SCOPE",sensitivities:[$s]}]}')")" \
    --argjson cleared_v "$(j_rule "Psychiatrists read mental-health notes" permit "$(jq -nc \
      --argjson p "$psychiatrist" --argjson s "$(j_sensitivity V)" \
      '{applies_to:[$p],data:[{_type:"ACCESS_DATA_SCOPE",sensitivities:[$s]}]}')")" \
    --argjson emergency "$(j_rule "Emergency treatment under the emergency justification alone" deny "$(jq -nc \
      --argjson pro "$(j_term professional)" --argjson sys "$(j_term system)" \
      --argjson e "$(j_coded HL7_ActReason ETREAT)" \
      '{applies_to:[{_type:"ACCESS_ACTOR_SCOPE",caller_kind:$pro},{_type:"ACCESS_ACTOR_SCOPE",caller_kind:$sys}],
        purposes:[$e],emergency_override:true}')")" \
    --argjson nurse "$(j_rule "Nurses do not record diagnoses" deny "$(jq -nc \
      --argjson c "$(j_role_code NURSE)" --argjson w "$(j_term write)" --arg t "$H_T_DIAGNOSIS" \
      '{applies_to:[{_type:"ACCESS_ACTOR_SCOPE",role:$c}],operations:[$w],
        data:[{_type:"ACCESS_DATA_SCOPE",templates:[$t]}]}')")" \
    --argjson clinical "$(j_rule "Professionals under a clinical role alone" deny "$(jq -nc \
      --argjson pro "$(j_term professional)" --argjson only "$(j_rule "The clinical roles" permit "$(jq -nc \
        --argjson c "$(j_role_code CLINICIAN)" --argjson n "$(j_role_code NURSE)" \
        '{applies_to:[{_type:"ACCESS_ACTOR_SCOPE",role:$c},{_type:"ACCESS_ACTOR_SCOPE",role:$n}]}')")" \
      '{applies_to:[{_type:"ACCESS_ACTOR_SCOPE",caller_kind:$pro}],exceptions:[$only]}')")" \
    '[$clinical,$cleared_r,$cleared_v,$emergency,$nurse]')"
  if [[ -n "$lab" ]]; then
    rules="$(jq -c --argjson lab "$(j_rule "The lab system writes lab results alone" deny "$(jq -nc \
      --argjson p "$(j_party AGENT "$lab")" --argjson w "$(j_term write)" \
      --argjson only "$(j_rule "Its lab results" permit "$(jq -nc --arg t "$H_T_LAB" \
        '{data:[{_type:"ACCESS_DATA_SCOPE",templates:[$t]}]}')")" \
      '{applies_to:[{_type:"ACCESS_ACTOR_SCOPE",party:$p}],operations:[$w],exceptions:[$only]}')")" \
      '. + [$lab]' <<<"$rules")"
  fi
  printf '%s' "$rules"
}

# The controller's ACCESS_POLICY: the mental-health note very restricted, the
# HIV result restricted, a care relationship with a one-day grace and a
# purpose required, the subject view withholding the roles of a person who
# accessed (EHDS Art. 9(3)), the emergency justification of the emergency
# physicians under ETREAT, and the rules of j_rules, for the lab system's
# AGENT `lab` when one is given.
j_policy() {
  local arch="openEHR-EHR-ACCESS_POLICY.controller.v1" lab="${1:-}"
  jq -nc --arg a "$arch" --argjson c "$(j_party ORGANISATION "$(hv hospital)")" \
    --argjson rules "$(j_rules "$lab")" \
    --argjson etreat "$(j_coded HL7_ActReason ETREAT)" \
    --argjson physician "$(j_role_code EMERGENCY_PHYSICIAN)" \
    --arg mental "$H_T_MENTAL" --arg hiv "$H_T_HIV" \
    --argjson v "$(j_sensitivity V)" --argjson r "$(j_sensitivity R)" \
    --argjson person "$(j_term person)" --argjson roles "$(j_term accessor_roles)" \
    --argjson ground "$(j_coded urn:example:national-law art-9-3)" '{_type:"ACCESS_POLICY",
    name:{_type:"DV_TEXT",value:"Sint Example Ziekenhuis access policy"},archetype_node_id:$a,
    archetype_details:{_type:"ARCHETYPED",archetype_id:{_type:"ARCHETYPE_ID",value:$a},rm_version:"1.2.0"},
    controller:$c,
    classifications:[
      {_type:"ACCESS_CLASSIFICATION",name:{_type:"DV_TEXT",value:"Mental health"},archetype_node_id:"at0002",
       data:{_type:"ACCESS_DATA_SCOPE",templates:[$mental]},sensitivities:[$v]},
      {_type:"ACCESS_CLASSIFICATION",name:{_type:"DV_TEXT",value:"HIV results"},archetype_node_id:"at0002",
       data:{_type:"ACCESS_DATA_SCOPE",templates:[$hiv]},sensitivities:[$r]}],
    care_relationship_required:true,
    relationship_grace:{_type:"DV_DURATION",value:"P1D"},
    purpose_required:true,
    justifications:[{_type:"ACCESS_JUSTIFICATION",purposes:[$etreat],emergency:true,
      applies_to:[{_type:"ACCESS_ACTOR_SCOPE",role:$physician}]}],
    log_restrictions:[{_type:"ACCESS_LOG_RESTRICTION",name:{_type:"DV_TEXT",value:"Roles withheld"},
      archetype_node_id:"at0003",accessor_kinds:[$person],withheld:[$roles],legal_grounds:[$ground]}],
    rules:$rules}'
}

# A DV_INTERVAL<DV_DATE_TIME> from `lower` to `upper` (UTC dates), each a
# whole day; an empty `upper` is unbounded.
j_instants() {
  jq -nc --arg l "$1T00:00:00Z" --arg u "${2:+$2T23:59:59Z}" '{_type:"DV_INTERVAL",
    lower:{_type:"DV_DATE_TIME",value:$l},lower_unbounded:false,lower_included:true}
    + (if $u == "" then {upper_unbounded:true,upper_included:false}
       else {upper:{_type:"DV_DATE_TIME",value:$u},upper_unbounded:false,upper_included:true} end)'
}

# A directive of `kind` and `effect` named `name`, with `extra` merged in.
j_directive() {
  local kind="$1" effect="$2" name="$3" extra="${4:-}"
  [[ -n "$extra" ]] || extra='{}'
  jq -nc --arg n "$name" --argjson k "$(j_term "$kind")" --argjson e "$(j_effect "$effect")" \
    --argjson x "$extra" '{_type:"ACCESS_DIRECTIVE",name:{_type:"DV_TEXT",value:$n},
    archetype_node_id:"at0001",kind:$k,effect:$e,emergency_override:true} + $x'
}

# An actor scope naming the party `id` of RM type `type`.
j_naming() { local type="$1" id="$2"; jq -nc --argjson p "$(j_party "$type" "$id")" '[{party:$p}]'; }

# Eva's directives: Gina restricted, mental health denied except to Dr. Smit,
# the regional consent for treatment from `consent_from` to `consent_to`,
# and Frank's delegation; with `opt_out` set,
# her opt-out from the access services too; with `lifted` set, without the
# restriction against Gina, which binds every system's reads (#7365).
j_eva_settings() {
  local consent_from="$1" consent_to="$2" opt_out="${3:-}" lifted="${4:-}"
  local -a directives=()
  [[ -n "$lifted" ]] || directives+=(
    "$(j_directive restriction deny "Gina restricted" "{\"applies_to\":$(j_naming PERSON "$(hv person_gina)")}")"
  )
  directives+=(
    "$(j_directive consent deny "Mental health, except Dr. Smit" "$(jq -nc --arg t "$H_T_MENTAL" \
      --argjson x "$(j_directive consent permit "Dr. Smit" "{\"applies_to\":$(j_naming PERSON "$(hv person_carla)")}")" \
      '{data:[{templates:[$t]}],exceptions:[$x]}')")"
    "$(j_directive consent permit "Regional sharing" "$(jq -nc --argjson g "$(j_naming GROUP "$(hv region)")" \
      --argjson p "$(j_coded HL7_ActReason TREAT)" \
      --argjson v "$(j_instants "$consent_from" "$consent_to")" \
      '{applies_to:$g,purposes:[$p],time_validity:$v,emergency_override:false,
        identifiers:[{_type:"DV_IDENTIFIER",issuer:"urn:oid:2.999.7.1",id:"regional-opt-in",type:"BPPC"}]}')")"
    "$(j_directive delegation permit "Frank represents Eva" "$(jq -nc --argjson p "$(j_party PERSON "$(hv person_frank)")" \
      --argjson r "$(j_term representative)" '{applies_to:[{party:$p,relationship:$r}],emergency_override:false}')")"
  )
  [[ -n "$opt_out" ]] && directives+=("$(j_directive opt_out deny "Opt-out from the access services")")
  printf '%s\n' "${directives[@]}" | jq -sc --argjson d "$(j_term restricted)" \
    '{_type:"ACCESS_DIRECTIVE_SETTINGS",default_access:$d,gate_keepers:[{_type:"PARTY_SELF"}],directives:.}'
}

# Commits `settings` as the EHR_ACCESS settings of `ehr` through instance
# `n` as `who`, her own gate-keeper, in a CONTRIBUTION over the current
# version (RM EHR IM, EHR_ACCESS "versioned via the normal mechanism").
h_settings() {
  local n="$1" who="$2" ehr="$3" settings="$4" current
  h_call "$n" "$who" GET "$HX/ehr/$ehr/ehr_access"
  current="$(jq -r '.uid.value // empty' <<<"$H_BODY")"
  [[ -n "$current" ]] || current="$(h_version)"
  h_call "$n" "$who" POST "/ehr/$ehr/contribution" "$(jq -nc --arg p "$current" --argjson s "$settings" \
    --argjson m "$(j_coded openehr 251)" --argjson c "$(j_coded openehr 532)" '{_type:"CONTRIBUTION",
    versions:[{_type:"ORIGINAL_VERSION",preceding_version_uid:{_type:"OBJECT_VERSION_ID",value:$p},
      lifecycle_state:$c,commit_audit:{_type:"AUDIT_DETAILS",change_type:$m,committer:{_type:"PARTY_SELF"}},
      data:{_type:"EHR_ACCESS",archetype_node_id:"openEHR-EHR-EHR_ACCESS.access_directives.v1",
        archetype_details:{_type:"ARCHETYPED",rm_version:"1.2.0",
          archetype_id:{_type:"ARCHETYPE_ID",value:"openEHR-EHR-EHR_ACCESS.access_directives.v1"}},
        name:{_type:"DV_TEXT",value:"EHR Access"},settings:$s}}],
    audit:{_type:"AUDIT_DETAILS",change_type:$m,committer:{_type:"PARTY_SELF"}}}')"
  [[ "$H_CODE" = 201 || "$H_CODE" = 200 || "$H_CODE" = 204 ]]
}

# ── Assertions ────────────────────────────────────────────────────────────────

# The access-log expectations, one per scenario request:
# `<request id>|<result>|<reason or ->|<emergency true/false>|<what>`.
H_EXPECT=()

# Notes the access-log entry the last call must have written.
h_expect() {
  local result="$1" reason="${2:--}" emergency="${3:-false}" what="$4"
  [[ -n "$H_RID" ]] && H_EXPECT+=("$H_RID|$result|$reason|$emergency|$what")
}

# A read of the composition `c` of the EHR `ehr` through instance `n` as `who`
# declaring `purpose`, asserting the status `code` and, for a 403, the
# refusal `refusal`; the access-log entry it must write is noted, naming
# `logged` where the caller is told another refusal than the one that decided.
h_read() {
  local n="$1" who="$2" ehr="$3" c="$4" purpose="$5" code="$6" refusal="${7:-}" what="$8"
  local logged="${9:-$refusal}"
  # An access that rests on the emergency justification, by the emergency
  # physician, names it with its reason (EHDS Art. 11(5)).
  local emergency=false
  [[ "$purpose" = ETREAT && "$who" = p:dirk ]] && emergency=true
  h_call "$n" "$who" GET "/ehr/$ehr/composition/$(hv "$c")" "" "$purpose"
  h_assert_code "$code" "$what (instance $n): ${H_BODY:0:300}"
  case "$code" in
    200) h_expect granted - "$emergency" "$what" ;;
    403) assert_eq "$refusal" "$(h_refusal)" "$what: the refusal code"
      assert_not_contains "$H_BODY" "refused-restricted" "$what: a 403 says nothing of a restriction"
      h_expect refused "$logged" "$emergency" "$what" ;;
    404) assert_not_contains "$(tr '[:upper:]' '[:lower:]' <<<"$H_BODY")" "restrict" \
        "$what: a 404 says nothing of a restriction"
      assert_not_contains "$H_BODY" "refused-" "$what: a 404 names no refusal"
      h_expect refused "$refusal" "$emergency" "$what" ;;
    *) ;;
  esac
}

# The composition ids an AQL query over the EHR `ehr` returns to `who`
# through instance `n`, sorted, one per line; `extra` is appended to the
# statement (LIMIT and OFFSET).
h_rows() {
  local n="$1" who="$2" ehr="$3" purpose="$4" extra="${5:-}"
  h_call "$n" "$who" POST "/query/aql?ehr_id=$ehr" "$(jq -nc --arg e "$ehr" --arg x "$extra" \
    '{q:("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr ORDER BY c/uid/value" + $x),
      query_parameters:{ehr:$e}}')" "$purpose"
  jq -r '.rows[]?[0] | split("::")[0]' <<<"$H_BODY" 2>/dev/null
}

# The COUNT the same query answers.
h_count() {
  local n="$1" who="$2" ehr="$3" purpose="$4"
  h_call "$n" "$who" POST "/query/aql?ehr_id=$ehr" "$(jq -nc --arg e "$ehr" \
    '{q:"SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr",
      query_parameters:{ehr:$e}}')" "$purpose"
  jq -r '.rows[0][0] // empty' <<<"$H_BODY" 2>/dev/null
}

# Asserts that `who` through instance `n` queries exactly the compositions
# named (by setup name) in `expected`, that COUNT agrees, and that pages of
# one row walk the same set.
h_query_agrees() {
  local n="$1" who="$2" ehr="$3" purpose="$4" expected="$5" what="$6"
  local want got count paged i row name
  want="$(for name in $expected; do hv "$name"; printf '\n'; done | sed '/^$/d' | sort)"
  got="$(h_rows "$n" "$who" "$ehr" "$purpose")"
  assert_eq "$want" "$got" "$what: the rows of $who"
  count="$(h_count "$n" "$who" "$ehr" "$purpose")"
  assert_eq "$(sed '/^$/d' <<<"$want" | wc -l | tr -d ' ')" "${count:-none}" "$what: the COUNT of $who"
  paged=""
  for i in $(seq 0 9); do
    row="$(h_rows "$n" "$who" "$ehr" "$purpose" " LIMIT 1 OFFSET $i")"
    [[ -z "$row" ]] && break
    paged+="$row"$'\n'
  done
  assert_eq "$got" "$(sed '/^$/d' <<<"$paged")" "$what: pages of one row of $who"
}

# Reads the entries of the whole access log, across EHRs, that `condition` keeps
# with AQL as `who`, through instance 1.
h_whole_log() {
  local who="$1" condition="$2" purpose="${3:-}"
  h_call 1 "$who" POST /query/aql "$(jq -nc --arg c "$condition" \
    '{q: ("SELECT l FROM ACCESS_LOG_ENTRY l WHERE " + $c), fetch: 1000}')" "$purpose"
}

# Asserts each noted access-log expectation: exactly one entry for its
# request, with the result, the refusal and the emergency justification noted.
h_check_log() {
  local row rid result reason emergency what entries
  for row in "${H_EXPECT[@]}"; do
    IFS='|' read -r rid result reason emergency what <<<"$row"
    h_whole_log p:hans "l/channel/request_id = '$rid'"
    entries="$(jq -c '[.rows[]?[0] | {result: .outcome.result.defining_code.code_string,
      reason: (.outcome.reason.defining_code.code_string // "-"),
      emergency: ([.authorisations[]? | select(.kind.defining_code.code_string == "emergency"
        and .reason != null)] | length > 0)}]' \
      <<<"$H_BODY" 2>/dev/null)"
    assert_eq "[{\"result\":\"$result\",\"reason\":\"$reason\",\"emergency\":$emergency}]" "$entries" \
      "$what: the access-log entries of request $rid"
  done
}

# ── The family ────────────────────────────────────────────────────────────────

probes_hospital() {
  bold "A hospital scenario on two instances behind FerroSMART, $HS_UPSTREAM upstream (#5610, #5832)"
  if ! command -v ferrohealth-sop >/dev/null 2>&1 || ! command -v jq >/dev/null 2>&1; then
    uncovered "the hospital scenario (#5610)" "ferrohealth-sop or jq is not available on this host"
    return 0
  fi
  local dir
  if ! dir="$(pgp_material hospital)" || [[ -z "$dir" ]]; then
    uncovered "the hospital scenario (#5610)" "ferrohealth-sop would not generate a probe key"
    return 0
  fi
  HOSPITAL_KEY_OVERLAY="$(replica_key_overlay "$dir" "$PROBE_TMP/hospital-key.yml" ferroehr ferroehr-2)"
  # The hospital keeps a local patient index: the EHR_STATUS names the
  # patient's PERSON, whose care relationships the evaluator reads.
  export FERROEHR_EHR_INDEX=local
  hospital_files

  probe "P-HOSP-BOOT" "$PROBE_WORKING" "deployment" "#5610" \
    "two instances behind FerroSMART, with $HS_UPSTREAM upstream, boot"
  if ! hospital_up; then
    probe_fail "two serving instances behind FerroSMART" "$(replica_state "${HOSPITAL_FILES[@]}")"
    h_boot_log
    probe_done
    hospital_down
    unset FERROEHR_EHR_INDEX
    return 0
  fi
  probe_done

  hospital_discovery
  probe "P-HOSP-SETUP" "$PROBE_WORKING" "server" "#5610" \
    "SCIM, the demographic API and ITS-REST set the people, the parties and the record up"
  hospital_setup
  probe_done

  hospital_portal_boot || { hospital_down; unset FERROEHR_EHR_INDEX; return 0; }
  hospital_policy
  hospital_directives
  hospital_rbac
  hospital_abac
  hospital_systems
  hospital_queries
  hospital_care_and_consent
  hospital_scim_lifecycle
  hospital_portal
  hospital_self_registered
  hospital_ehr_launch
  hospital_viewer_records
  hospital_viewer_party
  hospital_viewer_membership
  hospital_viewer_values
  hospital_viewer_entries
  hospital_viewer_reach
  hospital_viewer_times
  hospital_viewer_cohort
  hospital_viewer_build
  hospital_viewer_archived
  hospital_viewer_sections
  hospital_viewer_extensions
  hospital_viewer_form
  hospital_viewer_states
  hospital_viewer_allergies
  hospital_viewer_stated
  hospital_viewer_versions
  hospital_log
  hospital_pixm

  hospital_down
  unset FERROEHR_EHR_INDEX
}

# FerroHEALTH-backlog #34: the discovery document describes the persons
# issuer, FerroSMART (#5832), never the machines issuer beside it.
hospital_discovery() {
  probe "P-HOSP-DISCOVERY" "$PROBE_WORKING" "server" "#5425 #5832" \
    "/.well-known/smart-configuration describes FerroSMART as the issuer, never the machines one"
  local n doc
  for n in 1 2; do
    doc="$(curl -s "$(h_base "$n")/ferroehr/rest/.well-known/smart-configuration")"
    assert_eq "$HS_ISSUER" "$(jq -r '.issuer // empty' <<<"$doc")" "instance $n: the issuer"
    assert_contains "$(jq -r '.token_endpoint // empty' <<<"$doc")" "$HS_ISSUER/" \
      "instance $n: the token endpoint is FerroSMART's"
    assert_not_contains "$doc" "8180" "instance $n: nothing of the machines issuer"
  done
  probe_done
}

hospital_rbac() {
  local eva
  eva="$(hv ehr_eva)"
  # Tracked by #5621: no controller policy says which templates a role may
  # write, and #5624: template limits bind system callers only.
  probe "P-HOSP-RBAC-NURSE" "$PROBE_WORKING" "server" "#5621 #5624" \
    "a nurse reads the vital signs and cannot commit the diagnosis template her role may not write"
  h_read 2 p:bram "$eva" c_vitals TREAT 200 "" "Nurse de Vries reads the vital signs"
  h_call 1 p:bram POST "/ehr/$eva/composition" "$(h_composed p:bram "$(h_example "$H_T_DIAGNOSIS")")" TREAT
  h_assert_code 403 "a NURSE commits the diagnosis template (#5621): ${H_BODY:0:300}"
  # A commit that was stored is named, so the probes after this one judge
  # the record as it stands.
  [[ "$H_CODE" = 201 ]] && hv_set c_nurse_dx "$(h_vo)"
  probe_done
}

hospital_abac() {
  local eva
  eva="$(hv ehr_eva)"
  probe "P-HOSP-ABAC-CARE" "$PROBE_WORKING" "server" "#5610 #5737" \
    "Dr. Jansen reads the cardiology data she treats Eva for, with a purpose, on both instances"
  h_read 1 p:anna "$eva" c_encounter TREAT 200 "" "Dr. Jansen reads the encounter"
  h_read 2 p:anna "$eva" c_vitals TREAT 200 "" "Dr. Jansen reads the vital signs"
  h_read 1 p:anna "$eva" c_encounter "" 403 refused-purpose-missing "Dr. Jansen without a purpose"
  h_read 2 p:anna "$eva" c_encounter ETREAT 403 refused-policy-denied \
    "Dr. Jansen with a purpose she may not declare"
  probe_done

  probe "P-HOSP-ABAC-CLEARANCE" "$PROBE_WORKING" "server" "#5610" \
    "Nurse de Vries reads the vital signs but not the HIV result she is not cleared for"
  h_read 1 p:bram "$eva" c_vitals TREAT 200 "" "Nurse de Vries reads the vital signs"
  h_read 2 p:bram "$eva" c_hiv TREAT 403 refused-sensitivity "Nurse de Vries reads the HIV result"
  h_read 1 p:anna "$eva" c_hiv TREAT 200 "" "Dr. Jansen, cleared, reads the HIV result"
  probe_done

  probe "P-HOSP-ABAC-RESTRICTION" "$PROBE_WORKING" "server" "#5633 #5636" \
    "Gina is refused everything of Eva's with a 404 that says nothing of the restriction"
  h_read 1 p:gina "$eva" c_vitals TREAT 404 refused-restricted "Gina reads the vital signs"
  h_read 2 p:gina "$eva" c_encounter TREAT 404 refused-restricted "Gina reads the encounter"
  h_call 1 p:gina GET "/ehr/$eva" "" TREAT
  h_assert_code 404 "Gina reads Eva's EHR"
  h_expect refused refused-restricted false "Gina reads Eva's EHR"
  h_call 2 p:gina GET "$HX/ehr/$eva/ehr_access" "" TREAT
  h_assert_code 404 "Gina reads Eva's EHR_ACCESS"
  assert_eq "" "$(h_rows 1 p:gina "$eva" TREAT)" "Gina's query of Eva's EHR returns nothing"
  probe_done

  probe "P-HOSP-ABAC-MENTAL" "$PROBE_WORKING" "server" "#5633 #5636" \
    "the mental-health note is refused to Dr. Jansen and readable by Dr. Smit"
  h_read 2 p:anna "$eva" c_mental TREAT 403 refused-consent-denied "Dr. Jansen reads the note"
  h_read 1 p:carla "$eva" c_mental TREAT 200 "" "Dr. Smit reads the note"
  probe_done

  probe "P-HOSP-ABAC-BREAKGLASS" "$PROBE_WORKING" "server" "#5627" \
    "Dr. Bakker reads the restricted HIV result only under the emergency justification with a reason, recorded"
  h_read 1 p:dirk "$eva" c_hiv TREAT 403 refused-sensitivity "Dr. Bakker without an emergency"
  h_read 2 p:dirk "$eva" c_hiv ETREAT 200 "" "Dr. Bakker declares an emergency"
  h_read 1 p:bram "$eva" c_hiv ETREAT 403 refused-policy-denied \
    "a nurse declaring an emergency without the role"
  probe_done
}

hospital_systems() {
  local eva
  eva="$(hv ehr_eva)"
  probe "P-HOSP-LAB-COMMIT" "$PROBE_WORKING" "server" "#5610" \
    "the lab system commits a lab result into Eva's record under its commit_composition grant"
  # A relayed person act names the professional by an identifier (EHDS
  # Art. 13(4)): the technician who validated the result.
  # The result names the lab as its facility, which the lab's grant covers.
  h_call 2 sys:lab-system POST "/ehr/$eva/composition" "$(h_example "$H_T_LAB" | jq -c '.composer =
    {_type:"PARTY_IDENTIFIED",name:"Lab technician",identifiers:[{_type:"DV_IDENTIFIER",
      issuer:"urn:oid:2.999.7.9",id:"lab-technician-1",type:"employee"}]}
    | if .context then .context.health_care_facility = {_type:"PARTY_IDENTIFIED",name:"Laboratory",
        identifiers:[{_type:"DV_IDENTIFIER",issuer:"urn:oid:2.999.7.9",id:"lab-1",type:"facility"}]} else . end')" TREAT
  hv_set c_lab "$(h_vo)"
  if [[ "$H_CODE" = 201 ]]; then
    h_expect granted - false "the lab system's commit"
  else
    h_fail_call "201 for the lab system's result"
  fi
  probe_done

  probe "P-HOSP-HIE-CONSENT" "$PROBE_WORKING" "server" "#5633 #5636 #7365" \
    "the HIE clients read nothing while Eva restricts Gina; once lifted the member reads under her consent and an outside client is refused"
  h_read 1 sys:hie-member "$eva" c_vitals TREAT 404 refused-restricted \
    "the member provider's client while Eva restricts Gina"
  # Refused with or without the restriction, so it is told the refusal it gets
  # once Eva lifts it, and the log names the restriction (EHDS Art. 8).
  h_read 2 sys:hie-outside "$eva" c_vitals TREAT 403 refused-consent-required \
    "the outside client while Eva restricts Gina" refused-restricted
  h_settings 1 "pt:eva:$eva" "$eva" "$(j_eva_settings "$(h_day 0)" "$(h_day 365)" "" lifted)" \
    || h_fail_call "Eva lifts her restriction against Gina"
  h_read 1 sys:hie-member "$eva" c_vitals TREAT 200 "" "the member provider's client"
  h_read 2 sys:hie-outside "$eva" c_vitals TREAT 403 refused-consent-required "the outside client"
  h_settings 2 "pt:eva:$eva" "$eva" "$(j_eva_settings "$(h_day 0)" "$(h_day 365)")" \
    || h_fail_call "Eva restricts Gina again"
  probe_done
}

hospital_queries() {
  local eva lab=""
  eva="$(hv ehr_eva)"
  [[ -n "$(hv c_lab)" ]] && lab=c_lab
  probe "P-HOSP-AQL" "$PROBE_WORKING" "server" "#5633 #5636 #5735" \
    "AQL rows, COUNT and paging agree with the reads for every caller, on both instances"
  h_query_agrees 1 p:anna "$eva" TREAT "c_encounter c_vitals c_hiv c_diagnosis c_nurse_dx $lab" "Dr. Jansen"
  h_query_agrees 2 p:bram "$eva" TREAT "c_encounter c_vitals c_diagnosis c_nurse_dx $lab" "Nurse de Vries"
  h_query_agrees 1 p:carla "$eva" TREAT "c_encounter c_vitals c_mental c_hiv c_diagnosis c_nurse_dx $lab" "Dr. Smit"
  # Eva's EHR is restricted to Gina whole, so a query scoped to it answers as
  # an unknown EHR does, as her read of it does (security.md, "What a
  # professional sees").
  h_rows 2 p:gina "$eva" TREAT >/dev/null
  h_assert_code 404 "Gina's query scoped to Eva's EHR: ${H_BODY:0:200}"
  h_count 1 p:gina "$eva" TREAT >/dev/null
  h_assert_code 404 "Gina's COUNT scoped to Eva's EHR: ${H_BODY:0:200}"
  h_query_agrees 1 p:dirk "$eva" ETREAT "c_encounter c_vitals c_mental c_hiv c_diagnosis c_nurse_dx $lab" \
    "Dr. Bakker in an emergency"
  h_query_agrees 2 p:dirk "$eva" TREAT "" "Dr. Bakker without one"
  # Eva's restriction against Gina binds every system's query (#7365): the
  # member's client, which would read under her consent, is answered as for an
  # unknown EHR, and the outside client, refused either way, as for any EHR it
  # may read nothing of (EHDS Art. 8).
  h_rows 1 sys:hie-member "$eva" TREAT >/dev/null
  h_assert_code 404 "the member's client's query scoped to Eva's EHR: ${H_BODY:0:200}"
  h_query_agrees 2 sys:hie-outside "$eva" TREAT "" "the outside client"
  probe_done
}

hospital_care_and_consent() {
  local eva
  eva="$(hv ehr_eva)"
  probe "P-HOSP-OPT-OUT" "$PROBE_WORKING" "server" "#5633 #5636" \
    "the opt-out hides Eva from the access services but not from her clinicians; its withdrawal restores access"
  h_settings 1 "pt:eva:$eva" "$eva" "$(j_eva_settings "$(h_day 0)" "$(h_day 365)" opt-out)" \
    || h_fail_call "Eva records her opt-out"
  h_read 2 sys:access-service "$eva" c_vitals TREAT 404 refused-opt-out "the access service after the opt-out"
  h_read 2 p:anna "$eva" c_vitals TREAT 200 "" "Dr. Jansen after the opt-out"
  h_read 1 sys:hie-member "$eva" c_vitals TREAT 404 refused-restricted \
    "the HIE client, no access service, after the opt-out: absent for the restriction against Gina"
  h_settings 2 "pt:eva:$eva" "$eva" "$(j_eva_settings "$(h_day 0)" "$(h_day 365)")" \
    || h_fail_call "Eva withdraws her opt-out"
  h_read 1 sys:access-service "$eva" c_vitals TREAT 200 "" "the access service after the withdrawal"
  probe_done

  probe "P-HOSP-CONSENT-ENDED" "$PROBE_WORKING" "server" "#5633 #5636" \
    "after the regional consent's validity ends the HIE client is refused"
  h_settings 1 "pt:eva:$eva" "$eva" "$(j_eva_settings "$(h_day -400)" "$(h_day -35)" "" lifted)" \
    || h_fail_call "the consent with its validity ended"
  h_read 2 sys:hie-member "$eva" c_vitals TREAT 403 refused-consent-required "the HIE client after the consent ended"
  h_settings 2 "pt:eva:$eva" "$eva" "$(j_eva_settings "$(h_day 0)" "$(h_day 365)" "" lifted)" \
    || h_fail_call "the consent restored"
  h_read 1 sys:hie-member "$eva" c_vitals TREAT 200 "" "the HIE client under the renewed consent"
  h_settings 1 "pt:eva:$eva" "$eva" "$(j_eva_settings "$(h_day 0)" "$(h_day 365)")" \
    || h_fail_call "Eva restricts Gina again"
  probe_done

  probe "P-HOSP-GRACE" "$PROBE_WORKING" "server" "#5610" \
    "a discharge decides on the other instance: within the grace Dr. Jansen reads, after it she is refused"
  h_care_validity care_eva_cardiology 1 admin "$(j_dates "$(h_day -10)" "$(h_day 0)")" \
    || h_fail_call "Eva's discharge today"
  h_read 2 p:anna "$eva" c_encounter TREAT 200 "" "Dr. Jansen within the grace"
  h_care_validity care_eva_cardiology 2 admin "$(j_dates "$(h_day -10)" "$(h_day -3)")" \
    || h_fail_call "Eva's discharge three days ago"
  h_read 1 p:anna "$eva" c_encounter TREAT 403 refused-no-care-relationship "Dr. Jansen after the grace"
  h_care_validity care_eva_cardiology 1 admin "$(j_dates "$(h_day -10)" "$(h_day 30)")" \
    || h_fail_call "Eva readmitted"
  h_read 2 p:anna "$eva" c_encounter TREAT 200 "" "Dr. Jansen after the readmission"
  probe_done

  probe "P-HOSP-ROLE-REMOVED" "$PROBE_WORKING" "server" "#5627" \
    "a role removed on one instance withdraws its clearance on the next request on the other"
  h_call 1 admin GET "/demographic/role/$(hv role_anna)"
  local version
  version="$(jq -r '.uid.value // empty' <<<"$H_BODY")"
  h_call 1 admin DELETE "/demographic/role/$version"
  [[ "$H_CODE" = 204 ]] || h_fail_call "204 for the removal of Dr. Jansen's role"
  h_read 2 p:anna "$eva" c_hiv TREAT 403 refused-sensitivity "Dr. Jansen after her role went"
  h_facts_role anna PHYSICIAN || h_fail_call "Dr. Jansen's role again"
  h_read 1 p:anna "$eva" c_hiv TREAT 200 "" "Dr. Jansen cleared again"
  probe_done
}

# A SCIM PATCH of the User `id` through instance `n` with `operations`.
scim_patch() {
  local n="$1" id="$2" operations="$3"
  h_call "$n" scim PATCH "/scim/v2/Users/$id" "$(jq -nc --argjson o "$operations" \
    '{schemas:["urn:ietf:params:scim:api:messages:2.0:PatchOp"],Operations:$o}')" "" application/scim+json
}

hospital_scim_lifecycle() {
  local eva bram
  eva="$(hv ehr_eva)"
  bram="$(hv person_bram)"
  probe "P-HOSP-SCIM-LIFECYCLE" "$PROBE_WORKING" "server" "#5628" \
    "SCIM update, deactivation, reactivation and deletion decide the next request on the other instance"
  scim_patch 1 "$bram" '[{"op":"replace","path":"name.formatted","value":"Bram de Vries RN"}]'
  h_assert_code 200 "SCIM updates Nurse de Vries: ${H_BODY:0:200}"
  h_read 2 p:bram "$eva" c_vitals TREAT 200 "" "Nurse de Vries after the update"
  scim_patch 2 "$bram" '[{"op":"replace","path":"active","value":false}]'
  h_assert_code 200 "SCIM deactivates Nurse de Vries"
  h_call 1 p:bram GET "/ehr/$eva/composition/$(hv c_vitals)" "" TREAT
  h_assert_code 403 "a deactivated nurse reads the vital signs: ${H_BODY:0:200}"
  h_call 2 p:bram GET "/ehr/$(hv ehr_piet)" "" TREAT
  h_assert_code 403 "a deactivated nurse is refused everywhere"
  scim_patch 1 "$bram" '[{"op":"replace","path":"active","value":true}]'
  h_assert_code 200 "SCIM reactivates Nurse de Vries"
  h_read 2 p:bram "$eva" c_vitals TREAT 200 "" "Nurse de Vries after the reactivation"
  h_call 1 scim DELETE "/scim/v2/Users/$bram"
  h_assert_code 204 "SCIM deletes Nurse de Vries"
  h_call 2 p:bram GET "/ehr/$eva/composition/$(hv c_vitals)" "" TREAT
  h_assert_code 403 "a deleted nurse reads the vital signs: ${H_BODY:0:200}"
  probe_done

  # A care team is a Group its client creates with FerroEHR's `careTeam`, under
  # its `write_care_relationship` grant (#5617).
  probe "P-HOSP-SCIM-GROUPS" "$PROBE_WORKING" "server" "#5617 #5735" \
    "a SCIM Group membership change decides access on the other instance"
  h_call 1 scim POST /scim/v2/Groups "$(jq -nc --arg m "$(hv person_dirk)" \
    '{schemas:["urn:ietf:params:scim:schemas:core:2.0:Group",
        "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:Group"],
      displayName:"Emergency department",externalId:"emergency-department",members:[{value:$m}],
      "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:Group":{careTeam:true}}')" "" \
    application/scim+json
  h_assert_code 201 "SCIM creates the emergency department with Dr. Bakker: ${H_BODY:0:300}"
  local group
  group="$(jq -r '.id // empty' <<<"$H_BODY")"
  if [[ -n "$group" ]]; then
    h_care care_eva_emergency 2 admin "$(j_care_of "$(hv person_eva)" GROUP "$group" \
      "$(j_dates "$(h_day -1)" "$(h_day 30)")")" || h_fail_call "Eva admitted to the emergency department"
  fi
  h_read 1 p:dirk "$eva" c_vitals TREAT 200 "" "Dr. Bakker, a member through SCIM, reads the vital signs"
  h_call 2 scim PATCH "/scim/v2/Groups/$group" "$(jq -nc --arg m "$(hv person_dirk)" \
    '{schemas:["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
      Operations:[{op:"remove",path:("members[value eq \"" + $m + "\"]")}]}')" "" application/scim+json
  # NOTE: RFC 7644 §3.5.2 lets a PATCH answer 200 with the resource or 204 without it.
  [[ "$H_CODE" = 204 ]] && H_CODE=200
  h_assert_code 200 "SCIM removes Dr. Bakker from the Group on the other instance: \
${H_BODY:0:300}"
  h_read 1 p:dirk "$eva" c_vitals TREAT 403 refused-no-care-relationship \
    "Dr. Bakker after SCIM removed him from the team"
  probe_done

  # A SCIM User's roles are ROLE parties the controller's rules name (#5625):
  # without a clinical role a professional reaches no record.
  probe "P-HOSP-SCIM-ROLE" "$PROBE_WORKING" "server" "#5625 #5735" \
    "a role removed through SCIM stops working on the next request on the other instance"
  scim_patch 1 "$(hv person_anna)" '[{"op":"remove","path":"roles[value eq \"CLINICIAN\"]"}]'
  h_assert_code 200 "SCIM removes Dr. Jansen's clinician role: ${H_BODY:0:300}"
  h_call 2 p:anna GET "/ehr/$eva/composition/$(hv c_encounter)" "" TREAT
  h_assert_code 403 "Dr. Jansen reads the encounter after her clinician role went"
  scim_patch 2 "$(hv person_anna)" '[{"op":"add","path":"roles","value":[{"value":"CLINICIAN"}]}]'
  h_assert_code 200 "SCIM gives Dr. Jansen her clinician role again: ${H_BODY:0:300}"
  h_read 1 p:anna "$eva" c_encounter TREAT 200 "" "Dr. Jansen with her clinician role again"
  probe_done
}

# Restarts both instances, one after the other, and reads Eva's EHR through
# her standalone launch on each; the discovery document still names
# FerroSMART. Behind FerroSMART patients and professionals sign in through
# one issuer (#5832).
hospital_portal_boot() {
  probe "P-HOSP-PORTAL-BOOT" "$PROBE_WORKING" "deployment" "#5610 #5688 #5832" \
    "both instances restart one after the other, and a patient's launch reads on each"
  hospital_files
  if ! hospital_restart; then
    probe_fail "two serving instances after a rolling restart" "$(replica_state "${HOSPITAL_FILES[@]}")"
    h_boot_log
    probe_done
    return 1
  fi
  local eva n
  eva="$(hv ehr_eva)"
  for n in 1 2; do
    h_portal_bound "$n" "pt:eva:$eva" "$eva"
    assert_eq 200 "$H_CODE" "Eva's launch reads her EHR on instance $n after the restart: ${H_BODY:0:300}"
  done
  probe_done
  hospital_discovery
}

# Reads the EHR `ehr` as `who` through instance `n` until the portal
# issuer's key space is active there: a 503 while it fills, then the answer,
# for at most a minute.
h_portal_bound() {
  local n="$1" who="$2" ehr="$3"
  for _ in $(seq 1 30); do
    h_call "$n" "$who" GET "/ehr/$ehr"
    [[ "$H_CODE" != 503 ]] && return 0
    sleep 2
  done
}

# The controller's administrator writes the ACCESS_POLICY through the admin
# API; Hans, the privacy officer, reads it.
hospital_policy() {
  probe "P-HOSP-POLICY" "$PROBE_WORKING" "server" "#5610 #5731" \
    "the controller's administrator writes the ACCESS_POLICY and the privacy officer reads it"
  H_IF_NONE_MATCH='*' h_call 2 p:controller PUT "$HX/admin/access_policy" "$(j_policy "$(hv lab)")"
  [[ "$H_CODE" = 201 ]] || h_fail_call "201 for the controller's ACCESS_POLICY"
  h_call 1 p:hans GET "$HX/admin/access_policy"
  h_assert_code 200 "Hans reads the policy on the other instance: ${H_BODY:0:200}"
  assert_eq true "$(jq -r '.care_relationship_required // .document.care_relationship_required // empty' \
    <<<"$H_BODY")" "the policy read back requires a care relationship"
  probe_done
}

# Eva, her own gate-keeper, records her directives through a CONTRIBUTION
# with her portal login.
hospital_directives() {
  probe "P-HOSP-DIRECTIVES" "$PROBE_WORKING" "server" "#5633 #5636 #5731" \
    "Eva records her directives in her EHR_ACCESS through a CONTRIBUTION with her portal login"
  local eva
  eva="$(hv ehr_eva)"
  h_settings 1 "pt:eva:$eva" "$eva" "$(j_eva_settings "$(h_day 0)" "$(h_day 365)")" \
    || h_fail_call "Eva commits her EHR_ACCESS"
  h_call 2 "pt:eva:$eva" GET "$HX/ehr/$eva/ehr_access"
  assert_eq 4 "$(jq '.settings.directives | length' <<<"$H_BODY" 2>/dev/null)" \
    "Eva reads her four directives back on the other instance"
  probe_done
}

hospital_portal() {
  local eva gina lab=""
  eva="$(hv ehr_eva)"
  gina="$(hv ehr_gina)"
  [[ -n "$(hv c_lab)" ]] && lab=c_lab
  probe "P-HOSP-SUBJECT" "$PROBE_WORKING" "server" "#5633" \
    "Eva reads her whole record and nobody else's"
  local c
  for c in c_encounter c_vitals c_mental c_hiv c_diagnosis; do
    h_read 1 "pt:eva:$eva" "$eva" "$c" "" 200 "" "Eva reads her $c"
  done
  h_query_agrees 2 "pt:eva:$eva" "$eva" "" \
    "c_encounter c_vitals c_mental c_hiv c_diagnosis c_nurse_dx $lab" "Eva"
  h_read 2 "pt:eva:$eva" "$gina" c_gina "" 403 refused-not-subject "Eva reads Gina's record"
  probe_done

  probe "P-HOSP-REPRESENTATIVE" "$PROBE_WORKING" "server" "#5633 #5613 #5731" \
    "Frank reads Eva's record as her representative, held to her directives, and not Gina's"
  h_read 1 "pt:frank:$eva" "$eva" c_vitals "" 200 "" "Frank reads Eva's vital signs"
  h_read 2 "pt:frank:$eva" "$eva" c_mental "" 403 refused-consent-denied "Frank reads Eva's mental-health note"
  h_read 1 "pt:frank:$eva" "$gina" c_gina "" 403 refused-not-represented "Frank reads Gina's record"
  probe_done
}

# Where the text `text` starts in the page `page`, or 0.
h_page_at() { local page="$1" text="$2"; awk -v t="$text" 'BEGIN { RS = "\001" } { print index($0, t) }' "$page"; }

# An app that registered itself chose its own name, logo and links, so the
# page Eva decides on says so above her decision, and that no administrator
# has checked them (RFC 7591 §5; FerroHEALTH/FerroSMART#1424). An app the
# hospital registered carries no such notice. A request that only signs her in
# opens on that page. One that asks for her record opens on the patient
# picker, whose page object names who registered the app for the decision the
# browser draws after it.
hospital_self_registered() {
  probe "P-HOSP-SELF-REGISTERED" "$PROBE_WORKING" "deployment" "#8099" \
    "the consent page tells Eva that an app registered itself and nobody checked it, and says no such thing of the hospital's app"
  local eva subject page app answer who
  local itself="registered itself with this server." unchecked="No administrator has checked them."
  eva="$(hv ehr_eva)"
  subject="$(cat "$(hs_dir)/subject-$eva" 2>/dev/null)"
  page="$(hs_dir)/consent-page"
  app="$(hs_self_register "Synthetic diary")"
  if [[ -z "$app" ]]; then
    probe_fail "an app that registered itself" "FerroSMART registered none"
    probe_done
    return 0
  fi
  for who in "$app" "$HS_APP"; do
    : > "$page"
    answer="$(HS_APP="$who" HS_CONSENT_PAGE="$page" hs_code_flow eva openid)"
    assert_eq true "$(jq -r '(.id_token // "") != ""' <<<"$answer" 2>/dev/null)" "Eva signs in to $who once she allows it"
    if [[ "$who" == "$app" ]]; then
      if [[ "$(h_page_at "$page" "Synthetic diary $itself")" == 0 || "$(h_page_at "$page" "$unchecked")" == 0 ]]; then
        probe_fail "the notice that Synthetic diary registered itself and nobody checked it" "$(h_page_words "$page")"
      elif [[ "$(h_page_at "$page" "$unchecked")" -ge "$(h_page_at "$page" 'value="accept"')" ]]; then
        probe_fail "the notice above the decision" "it comes after it"
      else
        echo "      the app that registered itself: the notice is on the page, above the decision"
      fi
    else
      assert_eq "0 0" "$(h_page_at "$page" "$itself") $(h_page_at "$page" "$unchecked")" \
        "the page of the hospital's app carries no such notice"
      echo "      the hospital's app: $(h_page_at "$page" "$itself") notices"
    fi
    answer="$(HS_APP="$who" HS_CONSENT_PAGE="$page" hs_code_flow eva "$HS_SELF_SCOPE" "" "$subject" "$eva")"
    assert_eq "$eva" "$(jq -r '.ehrId // empty' <<<"$answer" 2>/dev/null)" "the token response of $who carries her EHR"
    assert_eq "$([[ "$who" == "$app" ]] && echo false || echo true)" \
      "$(hs_page_object < "$page" | jq -r '.props.consent.app.registeredByAdmin' 2>/dev/null)" \
      "the patient flow's page says whether an administrator registered $who"
  done
  rm -f "$page"
  probe_done
}

# The words of the page `page`, for a failure.
h_page_words() {
  local page="$1"
  tr -s '\n' ' ' < "$page" | sed -E 's/<script[^>]*>[^<]*<\/script>//g; s/.*<body[^>]*>//; s/<[^>]*>/ /g; s/ +/ /g' | cut -c1-600
}

# Signs `user` in to the viewer through FerroSMART; the browser's cookies are
# in HS_JAR until h_viewer_leave.
h_viewer_sign_in() {
  local user="$1" location
  HS_JAR="$(mktemp "$PROBE_TMP/viewer.XXXXXX")"
  location="$(hs_redirect "$(h_viewer)/login")"
  if ! location="$(hs_authorize "$user" "$location")"; then
    h_viewer_leave
    return 1
  fi
  hs_redirect "$location" >/dev/null
}

# Drops the browser's cookies.
h_viewer_leave() { rm -f "$HS_JAR" "$HS_JAR".*; }

# The viewer's address.
h_viewer() { printf 'http://localhost:%s' "${FERROEHR_VIEWER_PORT:-3000}"; }

# Opens the viewer's page `path` as the signed-in user, or sends it the
# further curl arguments: its status in H_CODE,
# its component and props, the JSON the document embeds (Inertia protocol, The
# Page Object), in H_BODY. Nothing prints them, since they hold the record.
h_viewer_page() {
  local path="$1"
  shift
  H_CODE="$(curl -s -o "$HS_JAR.page" -w '%{http_code}' -c "$HS_JAR" -b "$HS_JAR" \
    -H 'Accept: text/html' "$@" "$(h_viewer)$path")"
  H_BODY="$(tr -d '\n' < "$HS_JAR.page" | sed -nE 's/.*<script data-page="app" type="application\/json">//p' \
    | sed 's/<\/script>.*//')"
}

# The value `filter` selects from the page h_viewer_page read, or nothing.
h_viewer_prop() { local filter="$1"; jq -r "$filter // empty" <<<"$H_BODY" 2>/dev/null; }

# Asserts whom the head of the record page h_viewer_page read names, for a
# professional who is no administrator (#8277): `name` with the birth date and
# the sex j_card_patient gives, or with `bare` the name alone, as a PERSON of no
# patient template gives it (#8282).
h_viewer_subject() {
  local what="$1" name="$2" card="${3:-full}" expected
  expected="read $name 1975-05-05 Female demographic"
  [[ "$card" = bare ]] && expected="read $name null null demographic"
  assert_eq "$expected" "$(h_viewer_prop '.props.record | "\(.state) \(.value.name) \(.value.birthDate) \(.value.sex) \(.value.namespace)"')" \
    "$what names its patient"
}

# The EHR launch from a record in the viewer (#7779): Dr. Jansen signs in to
# the viewer through FerroSMART, and the record's Open in item registers Eva's
# EHR at FerroSMART's launch API and sends the browser to the app with `iss`
# and `launch` (SMART App Launch 2.2.0, Launch App: EHR Launch); the app then
# takes her through FerroSMART, and the token response carries the EHR in
# context (FerroSMART docs/architecture.md §13.17).
hospital_ehr_launch() {
  probe "P-HOSP-EHR-LAUNCH" "$PROBE_WORKING" "server" "#7779 #5832" \
    "a record's Open in item in the viewer launches the app for Eva's EHR, and its token response carries that EHR"
  local eva viewer location code launch iss answer response
  eva="$(hv ehr_eva)"
  viewer="$(h_viewer)"
  # The viewer reads the record's status before it launches, which this policy
  # refuses to a caller that declares no purpose; the overlay gives it one.
  h_call 1 p:anna GET "/ehr/$eva/ehr_status"
  h_assert_code 403 "the status read without a purpose"
  echo "      without a purpose the CDR answers $H_CODE $(h_refusal)"
  assert_eq refused-purpose-missing "$(h_refusal)" "the status read without a purpose: the refusal code"
  h_call 1 p:anna GET "/ehr/$eva/ehr_status" "" TREAT
  h_assert_code 200 "the status read for treatment, refusal: $(h_refusal)"
  if ! h_viewer_sign_in anna; then
    probe_fail "Dr. Jansen signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$eva"
  h_viewer_subject "the record of Eva" "Eva Visser" bare
  code="$(curl -s -o "$PROBE_TMP/launch-body" -D "$PROBE_TMP/launch-headers" -w '%{http_code}' \
    -c "$HS_JAR" -b "$HS_JAR" -H 'Sec-Fetch-Site: same-origin' -H 'X-Inertia: true' \
    -H 'X-Requested-With: XMLHttpRequest' --data-urlencode "app=$HS_APP" "$viewer/patients/$eva/launch")"
  h_viewer_leave
  assert_eq 409 "$code" "the launch answers an Inertia external visit: $(head -c 300 "$PROBE_TMP/launch-body")"
  if [[ "$code" != 409 ]]; then
    local service
    for service in ferroehr-viewer ferrosmart; do
      echo "      log of $service:"
      hdc logs --no-color --tail 10 "$service" 2>&1 | sed 's/^/        /'
    done
    # The refusal codes alone, since an answer can name a patient.
    echo "      refusals either instance logged:"
    hdc logs --no-color --since 1m ferroehr ferroehr-2 2>&1 | grep -oE 'refused-[a-z-]+' | sort | uniq -c | sed 's/^/        /'
  fi
  location="$(sed -nE 's/^[Xx]-[Ii]nertia-[Ll]ocation: *//p' "$PROBE_TMP/launch-headers" | tr -d '\r')"
  assert_contains "$location" "$HS_LAUNCH_URL?" "the browser goes to the app's launch URL"
  echo "      the record's Open in item answers $code and opens ${location%%\?*}"
  iss="$(hs_param iss "$location")"
  launch="$(hs_param launch "$location")"
  assert_eq "$HS_BASE" "$iss" "the launch names the openEHR base as iss"
  if [[ -z "$launch" ]]; then
    probe_fail "a launch value" "none in ${location:0:200}"
    probe_done
    return 0
  fi
  answer="$(hs_code_flow anna "launch openid patient/composition-*.rs" "$launch")"
  response="$(jq -c '{ehrId, patient, scope}' <<<"$answer" 2>/dev/null)"
  assert_eq "$eva" "$(jq -r '.ehrId // empty' <<<"$answer" 2>/dev/null)" \
    "the app's token response carries Eva's EHR: ${response:-${answer:0:300}}"
  assert_contains "$(jq -r '.scope // empty' <<<"$answer" 2>/dev/null)" "launch" \
    "the app keeps the launch scope"
  echo "      the app's token response names Eva's EHR: $([[ "$(jq -r '.ehrId // empty' <<<"$answer" 2>/dev/null)" = "$eva" ]] && echo yes || echo no)"
  probe_done
}

# A relationship added in the viewer to a person whose memberships the store
# keeps on its own (#7941): the viewer saves the person's next version without
# them, and each stays as it was (The Relationship Store of the draft access
# control package; #7191).
hospital_viewer_party() {
  probe "P-HOSP-VIEWER-PARTY" "$PROBE_WORKING" "server" "#7941 #7191" \
    "a relationship added in the viewer leaves a person's coded memberships as they were"
  local gina ward before after
  local coded='[.relationships[]? | select(any(.details.items[]?;
    .value.defining_code.code_string == "member_of")) | {uid: .uid.value, target: .target.id.value}] | sort_by(.uid)'
  gina="$(hv person_gina)"
  ward="$(hv ward3)"
  h_call 1 admin GET "/demographic/person/$gina"
  h_assert_code 200 "the nurse before the viewer writes"
  before="$(jq -c "$coded" <<<"$H_BODY")"
  assert_eq true "$(jq --arg w "$ward" 'any(.[]; (.target | ascii_downcase) == ($w | ascii_downcase))' <<<"$before")" \
    "the nurse is a coded member of the ward"
  if ! h_viewer_sign_in hans; then
    probe_fail "the administrator signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_send "/parties/$gina/relationships" --data-urlencode "other=$(hv cardiology)" \
    --data-urlencode "name=Consults" --data-urlencode direction=outgoing
  h_viewer_leave
  assert_eq "302 /parties/$gina/relationships" "$H_CODE $H_TO" "the viewer takes the relationship"
  h_call 2 admin GET "/demographic/person/$gina"
  h_assert_code 200 "the nurse after the viewer wrote"
  after="$(jq -c "$coded" <<<"$H_BODY")"
  assert_eq "$before" "$after" "the coded memberships, each at the version it had"
  assert_eq 1 "$(jq '[.relationships[]? | select(.name.value == "Consults")] | length' <<<"$H_BODY")" \
    "the relationship the viewer added"
  probe_done
}

# A membership written in the viewer decides who opens a record (#8123): the
# nurse Gina is refused a patient of Psychiatry, may open the record while the
# administrator Hans has made her a member of it, and is refused again once
# the membership has ended (draft access control package, The Relationship
# Store).
hospital_viewer_membership() {
  probe "P-HOSP-VIEWER-MEMBERSHIP" "$PROBE_WORKING" "server" "#8123 #7191" \
    "a membership added in the viewer opens the ward's patients to a nurse, and its end closes them"
  local gina psychiatry patient uid version
  gina="$(hv person_gina)"
  psychiatry="$(hv psychiatry)"
  patient="$(hv ehr_objecting)"
  h_call 1 p:gina GET "/ehr/$patient/ehr_status" "" TREAT
  assert_eq "403 refused-no-care-relationship" "$H_CODE $(h_refusal)" "the nurse before the membership"
  if ! h_viewer_sign_in hans; then
    probe_fail "the administrator signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_send "/parties/$psychiatry/memberships" --data-urlencode "other=$gina" --data-urlencode "from=$(h_day -1)" --data-urlencode until=
  assert_eq "302 /parties/$psychiatry/relationships" "$H_CODE $H_TO" "the viewer takes the membership"
  h_viewer_page "/parties/$psychiatry/relationships?size=100"
  uid="$(jq -r --arg b "$gina" '[.props.party.relationships.value.rows[]? | select(.other == $b) | .membership // empty][0] // empty' \
    <<<"$H_BODY" 2>/dev/null)"
  assert_eq yes "$([[ -n "$uid" ]] && echo yes || echo no)" "the team's page links the membership"
  h_call 2 p:gina GET "/ehr/$patient/ehr_status" "" TREAT
  h_assert_code 200 "the nurse while the membership holds, refusal: $(h_refusal)"
  echo "      with the membership the CDR answers $H_CODE"
  h_viewer_page "/memberships/$uid"
  assert_eq "200 Membership live" \
    "$H_CODE $(h_viewer_prop .component) $(h_viewer_prop .props.membership.value.state)" "the membership's page"
  version="$(h_viewer_prop .props.membership.value.version)"
  h_viewer_send "/memberships/$uid/end" --data-urlencode "version=$version"
  assert_eq "302 /memberships/$uid" "$H_CODE $H_TO" "the viewer ends the membership"
  h_viewer_page "/memberships/$uid"
  assert_eq "200 ended" "$H_CODE $(h_viewer_prop .props.membership.value.state)" "the ended membership keeps its page"
  assert_eq 2 "$(h_viewer_prop '.props.revisions.value | length')" "the ended membership keeps its history"
  h_viewer_leave
  h_call 1 p:gina GET "/ehr/$patient/ehr_status" "" TREAT
  assert_eq "403 refused-no-care-relationship" "$H_CODE $(h_refusal)" "the nurse after the membership has ended"
  echo "      after its end the CDR answers $H_CODE $(h_refusal)"
  probe_done
}

# The record pages of the viewer against this CDR (#8060, #8041). A query that
# names no EHR leaves out a record that is not queryable and one whose person
# objected to research (ITS-REST 1.1.0 docs/query/Request.md), so the viewer
# names it and shows what the record holds; a record under a restriction of
# processing is the CDR's refusal (GDPR Art. 18(2)), never an empty record. A
# record refused for want of a care relationship opens on a purpose and a
# reason, and the access log keeps both (#8025).
hospital_viewer_records() {
  probe "P-HOSP-VIEWER-RECORDS" "$PROBE_WORKING" "server" "#8060 #8041" \
    "the viewer shows a record that is not queryable and one with a research objection, and the refusal of a restricted one"
  local record ehr
  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  for record in unqueryable objecting; do
    ehr="$(hv "ehr_$record")"
    h_viewer_page "/patients/$ehr"
    assert_eq "200 Record/Summary" "$H_CODE $(h_viewer_prop .component)" "the summary of the record $record"
    assert_eq 1 "$(h_viewer_prop '.props.summary.recent.value | length')" \
      "the summary of the record $record lists its composition"
    h_viewer_subject "the summary of the record $record" "Synthetic $record"
    h_viewer_page "/patients/$ehr/compositions"
    assert_eq "200 Record/Compositions" "$H_CODE $(h_viewer_prop .component)" "the compositions of the record $record"
    assert_eq 1 "$(h_viewer_prop .props.compositions.listing.value.total)" \
      "the compositions page of the record $record counts its composition"
    h_viewer_subject "the compositions page of the record $record" "Synthetic $record"
    echo "      the record $record: $H_CODE, $(h_viewer_prop .props.compositions.listing.value.total) composition"
  done
  h_viewer_page "/patients/$(hv ehr_dutch)"
  h_viewer_subject "the record of a legal name with a Dutch purpose" "Synthetic dutch" bare
  h_viewer_page "/patients/$(hv ehr_several)"
  assert_eq "read null several demographic" \
    "$(h_viewer_prop '.props.record | "\(.state) \(.value.name) \(.value.nameUnknown) \(.value.namespace)"')" \
    "the record of several names and none marked says so"
  assert_eq no "$([[ "$H_BODY" == *"Synthetic maiden"* ]] && echo yes || echo no)" "the page carries a name it cannot tell"
  for record in "" /compositions /problems /medication /results; do
    h_viewer_page "/patients/$(hv ehr_restricted)$record"
    assert_eq "403 Record/Refused processing-restricted" \
      "$H_CODE $(h_viewer_prop .component) $(h_viewer_prop .props.refusal)" "the restricted record's page '${record:-/}'"
    assert_eq 0 "$(h_viewer_prop '[.props | keys[] | select(. == "record" or . == "summary" or . == "compositions")] | length')" \
      "the restricted record's page '${record:-/}' carries no part of the record"
    echo "      the restricted record's page '${record:-/}': $H_CODE $(h_viewer_prop .props.refusal)"
  done
  h_viewer_leave
  probe_done

  # The access policy binds no value set of its own for a care role, so the
  # viewer offers HL7's, which the terminology server beside the CDR holds (#8110).
  probe "P-HOSP-VIEWER-CARE-ROLES" "$PROBE_WORKING" "server" "#8110" \
    "the viewer offers HL7's care roles, read from the shipped terminology server"
  local roles
  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  roles="$(curl -s -b "$HS_JAR" -c "$HS_JAR" -H 'Accept: application/json' "$(h_viewer)/care-roles")"
  h_viewer_leave
  assert_eq null "$(jq -c .failure <<<"$roles" 2>/dev/null)" "the read of the care roles: ${roles:0:300}"
  assert_eq "ATND CON PART RESP" \
    "$(jq -r '[.roles[]? | select(.terminology == "HL7_ParticipationType") | .code
      | select(IN("ATND", "CON", "PART", "RESP"))] | sort | join(" ")' <<<"$roles" 2>/dev/null)" \
    "HL7's attender, consultant, participation and responsible party are offered"
  echo "      the viewer offers $(jq '.roles | length' <<<"$roles" 2>/dev/null) care roles"
  probe_done

  probe "P-HOSP-VIEWER-JUSTIFIED" "$PROBE_WORKING" "server" "#8060 #8025" \
    "Dr. Bakker opens a refused record in the viewer on an emergency and a reason, and the access log keeps both"
  local piet reason code entries
  piet="$(hv ehr_piet)"
  reason="Synthetic emergency stated in the viewer"
  if ! h_viewer_sign_in dirk; then
    probe_fail "Dr. Bakker signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$piet"
  assert_eq "403 Record/Refused refused-no-care-relationship state" \
    "$H_CODE $(h_viewer_prop .component) $(h_viewer_prop .props.refusal) $(h_viewer_prop .props.offer.state)" \
    "the refused record offers a justification"
  code="$(curl -s -o /dev/null -w '%{http_code}' -c "$HS_JAR" -b "$HS_JAR" -H 'Sec-Fetch-Site: same-origin' \
    --data-urlencode purpose=ETREAT --data-urlencode "reason=$reason" "$(h_viewer)/patients/$piet/justification")"
  assert_eq 303 "$code" "the viewer takes the purpose and the reason"
  h_viewer_page "/patients/$piet"
  assert_eq "200 Record/Summary 1" \
    "$H_CODE $(h_viewer_prop .component) $(h_viewer_prop '.props.summary.recent.value | length')" \
    "the record opens and lists its composition"
  h_viewer_subject "the record opened on a justification" "Piet Jansen" bare
  assert_eq no "$([[ "$H_BODY" == *"$reason"* ]] && echo yes || echo no)" "the page carries the stated reason"
  h_viewer_leave
  # The drain writes each entry after its response.
  sleep 3
  h_whole_log p:hans "l/ehr_id/value = '$piet'"
  h_assert_code 200 "Hans reads the log of the opened record"
  entries="$(jq -c --arg p "$(hv person_dirk)" '[.rows[]?[0]
    | select(((.accessor.party.external_ref.id.value // "") | ascii_downcase) == ($p | ascii_downcase))]' <<<"$H_BODY")"
  assert_eq true "$(jq 'any(.[]; .outcome.result.defining_code.code_string == "refused"
    and .outcome.reason.defining_code.code_string == "refused-no-care-relationship")' <<<"$entries")" \
    "the access log keeps the refusal"
  assert_eq true "$(jq --arg r "$reason" '[.[] | select(.outcome.result.defining_code.code_string == "granted")]
    | length > 0 and all(.[]; any(.purposes[]?; .defining_code.code_string == "ETREAT")
      and any(.authorisations[]?; .kind.defining_code.code_string == "emergency" and .reason == $r))' <<<"$entries")" \
    "every access that opened the record names the emergency and its reason"
  # Codes and counts alone: the reason itself is never printed.
  echo "      the access log of the record, Dr. Bakker's entries: $(jq -r --arg r "$reason" 'def code: .outcome.result.defining_code.code_string;
    "refused \([.[] | select(code == "refused")] | length), granted \([.[] | select(code == "granted")] | length), of which with ETREAT, the emergency and the stated reason \([.[]
      | select(code == "granted" and any(.purposes[]?; .defining_code.code_string == "ETREAT")
        and any(.authorisations[]?; .kind.defining_code.code_string == "emergency" and .reason == $r))] | length)"' <<<"$entries")"
  probe_done
}

# Commits `body` into the EHR `ehr` as Dr. Smit; records its version uid as
# HV_<name>.
h_commit_values() {
  local name="$1" ehr="$2" body="$3"
  h_call 1 p:carla POST "/ehr/$ehr/composition" "$(h_composed p:carla "$body")" TREAT
  h_assert_code 201 "the composition $name: $(jq -c '[.detail, (.errors // [] | map(.path))] | tostring[0:600]' <<<"$H_BODY" 2>/dev/null)"
  hv_set "$name" "$(h_version)"
}

# What the viewer offers a clinician and a nurse (#8285, #8287, #8288, #8290):
# a record opens by its EHR id, a template the policy bars is named before the
# form is filled, and a refused status page names its reason. Each answer rests
# on the role alone, so it says nothing of a restriction (EHDS Art. 8).
hospital_viewer_reach() {
  probe "P-HOSP-VIEWER-REACH" "$PROBE_WORKING" "server" "#8285 #8287 #8288 #8290" \
    "the viewer offers a clinician and a nurse what they reach, opens a record by its EHR id and names why a page is refused"
  local eva user barred
  eva="$(hv ehr_eva)"
  for user in anna gina hans; do
    if ! h_viewer_sign_in "$user"; then
      probe_fail "$user signed in to the viewer" "the sign-in stopped"
      continue
    fi
    h_viewer_page /help
    barred="$(jq -r '.props.reach.barredTemplates | join(",")' <<<"$H_BODY" 2>/dev/null || echo unread)"
    case "$user" in
      hans) assert_eq "true true" "$(jq -r '.props.reach | "\(.administrator) \(.accessLog)"' <<<"$H_BODY" 2>/dev/null)" \
        "the administrator reaches the administrator's pages" ;;
      *) assert_eq "true false false" "$(jq -r '.props.reach | "\(.records) \(.administrator) \(.accessLog)"' <<<"$H_BODY" 2>/dev/null)" \
        "$user reads records and reaches none of the administrator's pages" ;;
    esac
    if [[ "$user" = gina ]]; then
      assert_eq "$H_T_DIAGNOSIS" "$barred" "the nurse is told which template the policy keeps from her"
    elif [[ "$user" = anna ]]; then
      assert_eq "" "$barred" "the policy keeps no template from Dr. Jansen"
      h_viewer_send /patients --data-urlencode "q=$eva"
      assert_eq "/patients/$eva" "$H_TO" "an EHR id searched for opens its record"
      h_viewer_page "/patients/$eva/status"
      assert_eq "200 Record/Status" "$H_CODE $(h_viewer_prop .component)" "the status of a record Dr. Jansen reads"
      h_viewer_page "/patients/$(hv ehr_piet)/status"
      assert_eq "403 Record/Refused refused-no-care-relationship" \
        "$H_CODE $(h_viewer_prop .component) $(h_viewer_prop .props.refusal)" "the status of a record she does not"
    fi
    h_viewer_leave
  done
  probe_done
}

# The problems of the patient summary of the corpus (#8311): one diagnosis under
# three headings, which read alike but for them. A heading is of the past by its
# code alone (LOINC 11348-0), a problem is inactive by its own status, and one
# without either is neither active nor past.
hospital_viewer_sections() {
  probe "P-HOSP-VIEWER-SECTIONS" "$PROBE_WORKING" "server" "#8311" \
    "the viewer names the section a problem stands in, and calls one past or inactive only where the record says so"
  local ehr summary bare
  ehr="$(hv ehr_objecting)"
  h_call 1 admin POST /definition/template/adl1.4 @corpus/templates/ckm/international-patient-summary.opt "" application/xml
  case "$H_CODE" in 201 | 409) ;; *) h_fail_call "the template of the patient summary" ;; esac
  summary="$(cat corpus/templates/ckm/international-patient-summary.example.json)"
  # The problems named $n, with no end and no status, in the section $in or in
  # each. The template requires three sections, so one without them says that
  # there is no information.
  # shellcheck disable=SC2016 # $n and $in belong to jq, not this shell
  bare='def problem: .archetype_node_id == "openEHR-EHR-EVALUATION.problem_diagnosis.v1";
    .content |= [.[] | if ($in == "" or .name.value == $in) and any(.items[]; problem)
        then .items |= map(select(problem))
      elif .name.value | IN("Medication Summary", "Allergies & Intolerances", "Problem List")
        then .items |= map(select(.archetype_node_id == "openEHR-EHR-EVALUATION.absence.v2"))
      else empty end]
    | (.content[].items[] | select(problem) | .data.items) |= [.[] | select(.archetype_node_id
        | IN("at0030", "openEHR-EHR-CLUSTER.problem_qualifier.v1") | not)]
    | (.content[].items[] | select(problem) | .data.items[] | select(.archetype_node_id == "at0002") | .value.value) = $n'
  h_commit_values c_filed_plain "$ehr" "$(jq -c --arg n "Synthetic filed" --arg in "" "$bare" <<<"$summary")"
  h_commit_values c_filed_coded "$ehr" "$(jq -c --arg n "Synthetic coded" --arg in "Past History of Illnesses" "$bare"'
    | (.content[] | select(.name.value == $in) | .name.mappings) = [{_type:"TERM_MAPPING",match:"=",target:{_type:"CODE_PHRASE",
        terminology_id:{_type:"TERMINOLOGY_ID",value:"LOINC"},code_string:"11348-0"}}]' <<<"$summary")"
  h_commit_values c_filed_inactive "$ehr" "$(jq -c --arg n "Synthetic inactive" --arg in "Problem List" '
    [.. | objects | select(.archetype_node_id? == "openEHR-EHR-CLUSTER.problem_qualifier.v1")][0] as $q | '"$bare"'
    | (.content[] | select(.name.value == $in) | .items[0].data.items) += [$q | .items |= [.[] | select(.archetype_node_id == "at0003")
        | .value.value = "Inactive" | .value.defining_code.code_string = "at0027"]]' <<<"$summary")"
  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$ehr/problems"
  assert_eq "200 Record/Problems" "$H_CODE $(h_viewer_prop .component)" "the problems page"
  assert_eq "Functional Status: open, Past History of Illnesses: open, Problem List: open" \
    "$(h_viewer_problem "Synthetic filed")" "one diagnosis under three headings of plain words"
  assert_eq "Past History of Illnesses: past" "$(h_viewer_problem "Synthetic coded")" "a problem under a heading coded as the past"
  assert_eq "Problem List: inactive" "$(h_viewer_problem "Synthetic inactive")" "a problem whose status says inactive"
  h_viewer_page "/patients/$ehr"
  assert_eq "200 Record/Summary read read read" "$H_CODE $(h_viewer_prop .component) $(h_viewer_prop '.props.summary
    | "\(.problems.state) \(.medication.state) \(.allergies.state)"')" "the lists of the summary with their sections"
  h_viewer_leave
  probe_done
}

# An allergy in either version of its archetype (#8794): one record holds version
# 1, one version 2 and one both. Version 2 calls at0064 "Unconfirmed", where
# version 1 says "Likely", keeps the manifestation in
# CLUSTER.adverse_reaction_event.v1 and says in at0130 whether it is active.
hospital_viewer_allergies() {
  probe "P-HOSP-VIEWER-ALLERGIES" "$PROBE_WORKING" "server" "#8794" \
    "the summary shows an allergy of version 1 and of version 2 of its archetype, each status as its version defines it"
  local file record
  # The published template of version 2 is a section, so the probe puts it in the
  # minimal composition, without the value sets of a terminology server.
  awk 'NR == FNR { if (/^  <definition>/) take = 1; else if (/^  <\/definition>/) take = 0; else if (take) section = section $0 "\n"; next }
    /^      <children xsi:type="C_ARCHETYPE_ROOT">/ { print; printf "%s", section; skip = 1; next }
    /^      <\/children>/ { skip = 0 } !skip' corpus/templates/ckm/full/ips-allergies-and-intolerances.opt corpus/fixtures/opt/valid/minimal_instruction.opt \
    | sed -e 's/minimal_instruction\.en\.v1/ferroehr_probe_allergies.v1/' -e 's/C_CODE_REFERENCE/C_CODE_PHRASE/; /<referenceSetUri>/d' \
    > "$PROBE_TMP/allergies.opt"
  for file in corpus/templates/ckm/international-patient-summary.opt "$PROBE_TMP/allergies.opt"; do
    h_call 1 admin POST /definition/template/adl1.4 "@$file" "" application/xml
    [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the template ${file##*/}"
  done
  h_allergy_first dutch Penicillin
  h_allergy_second several Latex at0064 Unconfirmed at0131 Active
  h_allergy_second several Kiwi at0065 Confirmed at0132 Inactive
  h_allergy_second several Peanut at0066 Refuted at0131 Active
  h_allergy_first objecting Penicillin
  h_allergy_second objecting Latex at0065 Confirmed at0131 Active
  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  for record in "dutch:Penicillin likely Rash" \
    "several:Kiwi resolved Hives, Latex unconfirmed Hives, Peanut refuted Hives" \
    "objecting:Latex confirmed Hives, Penicillin likely Rash"; do
    h_viewer_page "/patients/$(hv "ehr_${record%%:*}")"
    assert_eq "200 read ${record#*:}" "$H_CODE $(h_viewer_prop '.props.summary.allergies | "\(.state) \([.value[]
      | "\(.title) \(.certainty) \(.details | join("/"))"] | sort | join(", "))"')" "the allergies of the record ${record%%:*}"
  done
  h_viewer_leave
  probe_done
}

# Commits an allergy to `substance`, likely and with a rash, into the record
# `record` with version 1 of the archetype, in the patient summary of the corpus.
h_allergy_first() {
  local record="$1" substance="$2"
  # shellcheck disable=SC2016 # $n belongs to jq, not this shell
  h_commit_values "c_allergy_${record}_$substance" "$(hv "ehr_$record")" "$(jq -c --arg n "$substance" '
    def allergy: .archetype_node_id == "openEHR-EHR-EVALUATION.adverse_reaction_risk.v1";
    .content |= [.[] | if .name.value == "Allergies & Intolerances" then .items |= map(select(allergy))
      elif .name.value | IN("Medication Summary", "Problem List")
        then .items |= map(select(.archetype_node_id == "openEHR-EHR-EVALUATION.absence.v2"))
      else empty end]
    | (.content[].items[] | select(allergy) | .data.items[]) |= (
        if .archetype_node_id == "at0002" then .value.value = $n
        elif .archetype_node_id == "at0063" then .value.value = "Likely" | .value.defining_code.code_string = "at0064"
        elif .archetype_node_id == "at0009" then (.items[] | select(.archetype_node_id == "at0011") | .value.value) = "Rash"
        else . end)' corpus/templates/ckm/international-patient-summary.example.json)"
}

# Commits an allergy to `substance` with hives into the record `record` with
# version 2 of the archetype: the code and the text of its verification status,
# then those of its active or inactive status.
h_allergy_second() {
  local record="$1" substance="$2"
  # shellcheck disable=SC2016 # the names belong to jq, not this shell
  h_commit_values "c_allergy_${record}_$substance" "$(hv "ehr_$record")" "$(h_example ferroehr_probe_allergies.v1 \
    | jq -c --arg n "$substance" --arg s "$3" --arg status "$4" --arg a "$5" --arg active "$6" '
    def text: {_type:"DV_TEXT",value:.};
    def coded($terminology; $code): {_type:"DV_CODED_TEXT",value:.,defining_code:{_type:"CODE_PHRASE",
      terminology_id:{_type:"TERMINOLOGY_ID",value:$terminology},code_string:$code}};
    def element($node; $name): {_type:"ELEMENT",archetype_node_id:$node,name:($name | text),value:.};
    def root($type; $id; $name): {_type:$type,archetype_node_id:$id,name:($name | text),
      archetype_details:{_type:"ARCHETYPED",archetype_id:{_type:"ARCHETYPE_ID",value:$id},rm_version:"1.2.0"}};
    .content = [root("SECTION"; "openEHR-EHR-SECTION.adhoc.v1"; "IPS Allergies and Intolerances") + {items:[
      root("EVALUATION"; "openEHR-EHR-EVALUATION.adverse_reaction_risk.v2"; "Adverse reaction risk") + {language,
        encoding:{_type:"CODE_PHRASE",terminology_id:{_type:"TERMINOLOGY_ID",value:"IANA_character-sets"},code_string:"UTF-8"},
        subject:{_type:"PARTY_SELF"},
        data:{_type:"ITEM_TREE",archetype_node_id:"at0001",name:("Tree" | text),items:[
          ($n | coded("probe"; "substance") | element("at0002"; "Substance")),
          ($active | coded("local"; $a) | element("at0130"; "Active/inactive status")),
          ($status | coded("local"; $s) | element("at0063"; "Verification status")),
          root("CLUSTER"; "openEHR-EHR-CLUSTER.adverse_reaction_event.v1"; "Adverse reaction event")
            + {items:["Hives" | coded("probe"; "hives") | element("at0006"; "Manifestation")]}]}}]}]')"
}

# What a record states is not there or not known (#8788), from the patient
# summary of the corpus: an exclusion names adverse reactions in the code of its
# element's name, and an absence of information names nothing by a code. It
# follows the allergies of the same record, which the statement stands beside.
hospital_viewer_stated() {
  probe "P-HOSP-VIEWER-STATED" "$PROBE_WORKING" "server" "#8788" \
    "the summary shows an exclusion of adverse reactions beside the allergies, and what is stated as not available, in their own words"
  local ehr
  ehr="$(hv ehr_several)"
  h_commit_values c_stated "$ehr" "$(jq -c '
    def of($id): map(select(.archetype_node_id == "openEHR-EHR-EVALUATION." + $id));
    .content |= [.[] | if .name.value == "Allergies & Intolerances" then .items |= of("exclusion_global.v1")
      elif .name.value == "Medication Summary" then .items |= of("absence.v2")
      elif .name.value == "Problem List" then .items |= of("exclusion_global.v1")
      else empty end]' corpus/templates/ckm/international-patient-summary.example.json)"
  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$ehr"
  assert_eq "200 read No known environmental allergies dated under Allergies & Intolerances" \
    "$H_CODE $(h_viewer_prop '.props.summary.stated | "\(.state) \([.value.allergies[]
      | "\(.words) \(if .start // .committed then "dated" else "undated" end) under \(.sections // [] | join("/"))"] | join(", "))"')" \
    "the exclusion of adverse reactions, and no exclusion of problems"
  assert_eq "read No information about medications" \
    "$(h_viewer_prop '.props.summary.stated | "\(.state) \([.value.unavailable[].words] | sort | join(", "))"')" \
    "what is stated as not available"
  assert_eq "read Kiwi, Latex, Peanut" \
    "$(h_viewer_prop '.props.summary.allergies | "\(.state) \([.value[].title] | sort | join(", "))"')" \
    "the allergies beside the statement"
  h_viewer_leave
  probe_done
}

# The medication orders and the vital signs of the older versions of their
# archetypes (#8796). The nodes the viewer reads stand in the same place in each,
# so the templates are derived from the ones of the later version.
hospital_viewer_versions() {
  probe "P-HOSP-VIEWER-VERSIONS" "$PROBE_WORKING" "server" "#8796" \
    "the summary shows medication orders and vital signs recorded with the older versions of their archetypes"
  local version ehr
  ehr="$(hv ehr_dutch)"
  sed -E -e 's/<value>Vital signs</<value>ferroehr_probe_vital_signs.v1</' \
    -e 's/OBSERVATION\.(blood_pressure|body_temperature|respiration)\.v2/OBSERVATION.\1.v1/; s/OBSERVATION\.pulse\.v2/OBSERVATION.pulse.v0/' \
    corpus/templates/ckm/vital-signs.opt > "$PROBE_TMP/older-vitals.opt"
  h_call 1 admin POST /definition/template/adl1.4 "@$PROBE_TMP/older-vitals.opt" "" application/xml
  [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the template of the older vital signs"
  h_commit_values c_older_vitals "$ehr" "$(h_example ferroehr_probe_vital_signs.v1 medium | jq -c '
    def reads: {"openEHR-EHR-OBSERVATION.blood_pressure.v1":{at0004:[123,"mm[Hg]"],at0005:[81,"mm[Hg]"]},
      "openEHR-EHR-OBSERVATION.pulse.v0":{at0004:[67,"/min"]},
      "openEHR-EHR-OBSERVATION.body_temperature.v1":{at0004:[36.5,"Cel"]},
      "openEHR-EHR-OBSERVATION.respiration.v1":{at0004:[15,"/min"]}};
    .content |= map(select(reads[.archetype_node_id])
      | reads[.archetype_node_id] as $read
      | .data.events |= .[0:1]
      | .data.events[0] |= (._type = "POINT_EVENT" | del(.math_function, .width, .sample_count)
        | .time.value = (now | todate)
        | (.data.items[] | select($read[.archetype_node_id])) |= ($read[.archetype_node_id] as $of
          | .value = {_type:"DV_QUANTITY",magnitude:$of[0],units:$of[1]})))')"
  for version in v0 v1 v2; do
    sed -e "s/INSTRUCTION\.minimal\.v1/INSTRUCTION.medication_order.$version/" \
      -e "s/minimal_instruction\.en\.v1/ferroehr_probe_medication_order_$version.v1/" \
      -e 's/DV_DURATION/DV_TEXT/; s/>DURATION</>STRING</; s/C_DURATION/C_STRING/; s/>PTM</>.*</; s/at0003/at0070/' \
      corpus/fixtures/opt/valid/minimal_instruction.opt > "$PROBE_TMP/order-$version.opt"
    h_call 1 admin POST /definition/template/adl1.4 "@$PROBE_TMP/order-$version.opt" "" application/xml
    [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the template of the order of $version"
    h_commit_values "c_older_order_$version" "$ehr" "$(h_example "ferroehr_probe_medication_order_$version.v1" medium \
      | jq -c --arg n "Synthetic $version" '(.. | objects | select(.archetype_node_id? == "at0002") | .items) = [{_type:"ELEMENT",
        archetype_node_id:"at0070",name:{_type:"DV_TEXT",value:"Medication item"},value:{_type:"DV_TEXT",value:$n}}]')"
  done
  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$ehr"
  assert_eq "200 read bloodPressure 123/81, pulse 67, respiration 15, temperature 36.5" \
    "$H_CODE $(h_viewer_prop '.props.summary.vitals | "\(.state) \([.value[]
      | select(.vital | IN("bloodPressure", "pulse", "temperature", "respiration"))
      | "\(.vital) \([.value, .second // empty | tonumber + 0] | join("/"))"]
      | sort | join(", "))"')" "the latest vital signs, of the older versions of their archetypes"
  assert_eq "read Synthetic v0, Synthetic v1, Synthetic v2" \
    "$(h_viewer_prop '.props.summary.medication | "\(.state) \([.value[].medication] | sort | join(", "))"')" \
    "the medication orders of the older versions of their archetype"
  h_viewer_leave
  probe_done
}

# The problems named `name` on the page h_viewer_page read: the headings of
# each and where it stands, in the order of the headings.
h_viewer_problem() {
  jq -r --arg n "$1" '[.props.problems.value[] | select(.name == $n)
    | "\(.sections | join(" / ")): \(.standing)"] | sort | join(", ")' <<<"$H_BODY" 2>/dev/null
}

# The laboratory result `name` of the results page h_viewer_page read: its
# bound, its value, its units, its text and the decimals it was stated with. A magnitude is a Real, which the CDR
# writes as 5.0, so the probe compares the number (RM 1.2.0 DV_QUANTITY).
h_viewer_result() {
  local name="$1"
  jq -r --arg n "$name" '.props.results.value[] | select(.name == $n) | "\(.bound) \(.value | if . then tonumber + 0 else . end) \(.units) \(.text) \(.precision)"' \
    <<<"$H_BODY" 2>/dev/null
}

# Runs the operator's command `ferroehr $@` in the first instance's container,
# as the book has it (website/book/src/installation/config-cli.md), its ids on
# standard input. `what` says what it does.
h_operate() {
  local what="$1" out code=0
  shift
  out="$(hdc exec -T ferroehr /usr/local/bin/ferroehr "$@" --operator probe 2>&1)" || code=$?
  [[ "$code" = 0 ]] || probe_fail "exit 0" "exit $code: $(tail -c 400 <<<"$out" | tr '\n' ' ')" "$what"
}

# An archived record against this CDR (#8224). The operator archives and
# restores it with a command (#8418). AQL reads no archived content,
# so its lists are empty as an empty record's are, and each page has to say that
# it is archived. Dr. Smit has no admin role: the read of whom the record is
# about says so to her.
hospital_viewer_archived() {
  probe "P-HOSP-VIEWER-ARCHIVED" "$PROBE_WORKING" "server" "#8224" \
    "a clinician learns on every page of an archived record that it is archived, and finds its content again after the restore"
  local ehr page before
  ehr="$(hv ehr_objecting)"
  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$ehr"
  before="$(h_viewer_prop '.props.summary.recent.value | length')"
  assert_eq "200 true" "$H_CODE $([[ "${before:-0}" -gt 0 ]] && echo true || echo false)" \
    "the record lists its compositions before the archive"
  h_operate "the operator archives the record" archive ehrs <<<"$ehr"
  for page in "" /compositions /problems /medication /results; do
    h_viewer_page "/patients/$ehr$page"
    assert_eq "200 read true" \
      "$H_CODE $(h_viewer_prop .props.record.state) $(h_viewer_prop '.props.record.value.archivedAt != null')" \
      "the archived record's page '${page:-/}' says that it is archived"
    [[ -n "$page" ]] || assert_eq 0 "$(h_viewer_prop '.props.summary.recent.value | length')" \
      "AQL answers no composition of the archived record"
  done
  h_operate "the operator restores the record" archive restore-ehrs <<<"$ehr"
  h_viewer_page "/patients/$ehr"
  assert_eq "200 true $before" \
    "$H_CODE $(h_viewer_prop '.props.record.value.archivedAt == null') $(h_viewer_prop '.props.summary.recent.value | length')" \
    "the restored record is not marked and lists what it did before"
  h_viewer_leave
  probe_done
}

# A recorded time in each form openEHR takes (#8217, BASE foundation_types
# Iso8601_date_time): a month alone, an hour without its minutes, a decimal
# comma and an offset in the compact form. The CDR stores and orders them, and the
# results page opens with each as it was recorded.
hospital_viewer_times() {
  probe "P-HOSP-VIEWER-TIMES" "$PROBE_WORKING" "server" "#8217" \
    "the CDR orders partial times and unusual forms of a time, and the viewer's results page opens with them"
  local ehr lab time at=0 times newest
  # Newest first, a partial time by its lowest moment.
  times=("2026-12-18T10" "2026-12-17T10:42:00,5+01:00" "2026-12-16T10:42:00+0100" "2026-05")
  newest="${times[*]}"
  ehr="$(hv ehr_objecting)"
  h_call 1 admin POST /definition/template/adl1.4 @crates/openehr-its/tests/fixtures/sdk/laborbefund.opt "" application/xml
  [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the template Laborbefund"
  lab="$(h_example Laborbefund | jq -c '
    .content[].data.events[].data.items |= [.[]
      | if .archetype_node_id == "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1" then .items |= map(
          if .archetype_node_id == "at0024" then .value = {_type:"DV_TEXT",value:"Synthetic time"}
          elif .archetype_node_id == "at0001" then del(.null_flavour) | .value = {_type:"DV_QUANTITY",magnitude:5,units:"mg/L"}
          else . end)
        else . end]')"
  for time in "${times[@]}"; do
    at=$((at + 1))
    h_commit_values "c_time_$at" "$ehr" "$(jq -c --arg t "$time" '.content[].data.events[].time.value = $t' <<<"$lab")"
  done

  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$ehr/results"
  h_viewer_subject "the results" "Synthetic objecting"
  assert_eq "200 Record/Results" "$H_CODE $(h_viewer_prop .component)" "the results page"
  assert_eq "$newest" "$(h_viewer_prop '[.props.results.value[] | select(.name == "Synthetic time") | .time] | join(" ")')" \
    "the times as they were recorded, newest first"
  echo "      the CDR orders a month, an hour, a decimal comma and a compact offset, and the page opens with them"
  h_viewer_leave
  probe_done
}

# Whose an entry is and what its value and its state mean (#8192, RM 1.2.0
# ENTRY.subject, INTERVAL_EVENT.math_function and ACTION.ism_transition): a
# foetus's pulse and a mean over a day never stand as the patient's reading,
# and an order whose action was cancelled is no current one.
hospital_viewer_entries() {
  probe "P-HOSP-VIEWER-ENTRIES" "$PROBE_WORKING" "server" "#8192" \
    "the viewer tells an entry about a foetus, a mean over a day and a cancelled order from the patient's own"
  local ehr pulse order action named code state ago
  ehr="$(hv ehr_objecting)"
  h_call 1 admin POST /definition/template/adl1.4 @corpus/templates/ckm/vital-signs.opt "" application/xml
  [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the vital signs template"
  # Both templates are FerroEHR's own test templates, no published ones: no
  # template of the corpus holds medication_order.v3, so they are derived here
  # from the minimal instruction and action, with the nodes the viewer reads.
  sed -e 's/INSTRUCTION\.minimal\.v1/INSTRUCTION.medication_order.v3/' -e 's/minimal_instruction\.en\.v1/ferroehr_probe_medication_order.v1/' \
    -e 's/DV_DURATION/DV_TEXT/; s/>DURATION</>STRING</; s/C_DURATION/C_STRING/; s/>PTM</>.*</; s/at0003/at0070/' \
    corpus/fixtures/opt/valid/minimal_instruction.opt > "$PROBE_TMP/order.opt"
  sed -e 's/minimal_action\.en\.v1/ferroehr_probe_cancelled_action.v1/' -e 's#<code_list>526</code_list>#<code_list>528</code_list><code_list>530</code_list><code_list>245</code_list>#' \
    corpus/templates/minimal_action.opt > "$PROBE_TMP/action.opt"
  for named in order action; do
    h_call 1 admin POST /definition/template/adl1.4 "@$PROBE_TMP/$named.opt" "" application/xml
    [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the template of the $named"
  done

  pulse="$(curl -s -u "$BASIC" -H 'Accept: application/json' \
    "$H1$HB/definition/template/adl1.4/Vital%20signs/example?detail_level=medium" | jq -c '
      .content |= map(select(.archetype_node_id == "openEHR-EHR-OBSERVATION.pulse.v2"))
      | .content |= .[0:1] | .content[0].data.events |= .[0:1]
      | (.content[0].data.events[0].data.items[] | select(.archetype_node_id == "at0004") | .value)
        = {_type:"DV_QUANTITY",magnitude:72,units:"/min"}')"
  h_commit_values c_entry_own "$ehr" "$(jq -c '.content[0].data.events[0] |= (._type = "POINT_EVENT"
    | del(.math_function, .width, .sample_count) | .time.value = (now - 180 | todate))' <<<"$pulse")"
  h_commit_values c_entry_mean "$ehr" "$(jq -c '.content[0].data.events[0] |= (._type = "INTERVAL_EVENT"
    | .time.value = (now - 120 | todate) | .width = {_type:"DV_DURATION",value:"PT24H"}
    | .math_function = {_type:"DV_CODED_TEXT",value:"mean",
        defining_code:{_type:"CODE_PHRASE",terminology_id:{_type:"TERMINOLOGY_ID",value:"openehr"},code_string:"146"}}
    | (.data.items[] | select(.archetype_node_id == "at0004") | .value.magnitude) = 90)' <<<"$pulse")"
  h_commit_values c_entry_foetus "$ehr" "$(jq -c '.content[0].subject = {_type:"PARTY_RELATED",name:"Foetus 1",
      relationship:{_type:"DV_CODED_TEXT",value:"foetus",
        defining_code:{_type:"CODE_PHRASE",terminology_id:{_type:"TERMINOLOGY_ID",value:"openehr"},code_string:"3"}}}
    | .content[0].data.events[0] |= (._type = "POINT_EVENT" | del(.math_function, .width, .sample_count)
      | .time.value = (now - 60 | todate)
      | (.data.items[] | select(.archetype_node_id == "at0004") | .value.magnitude) = 140)' <<<"$pulse")"

  # A donor whom only a reference names (RM 1.2.0 PARTY_PROXY.external_ref).
  h_commit_values c_entry_donor "$ehr" "$(jq -c --argjson p "$(j_party PERSON "$(hv person_piet)")" \
    '.content[0].subject = {_type:"PARTY_IDENTIFIED",external_ref:$p}
    | .content[0].data.events[0] |= (._type = "POINT_EVENT" | del(.math_function, .width, .sample_count)
      | .time.value = (now - 30 | todate)
      | (.data.items[] | select(.archetype_node_id == "at0004") | .value.magnitude) = 99)' <<<"$pulse")"

  # A required example leaves out what the template makes optional.
  order="$(h_example "ferroehr_probe_medication_order.v1" medium)"
  for named in kept cancelled resumed; do
    h_commit_values "c_order_$named" "$ehr" "$(jq -c --arg n "Synthetic $named" \
      '(.. | objects | select(.archetype_node_id? == "at0002") | .items) = [{_type:"ELEMENT",
        archetype_node_id:"at0070",name:{_type:"DV_TEXT",value:"Medication item"},value:{_type:"DV_TEXT",value:$n}}]' <<<"$order")"
  done
  action="$(h_example ferroehr_probe_cancelled_action.v1 medium)"
  # The resumed order was suspended, and the step that sets it going again
  # names its state and no transition (RM 1.2.0 ISM_TRANSITION.transition, 0..1).
  while read -r named order code state ago <&3; do
    h_commit_values "c_action_$named" "$ehr" "$(jq -c --arg id "$(hv "c_order_$order")" --arg code "$code" \
      --arg state "$state" --argjson ago "$ago" '
    .content |= .[0:1] | del(.content[0].description.items) | .content[0].time.value = (now - $ago | todate)
    | .content[0].ism_transition = {_type:"ISM_TRANSITION",
        current_state:{_type:"DV_CODED_TEXT",value:$state,
          defining_code:{_type:"CODE_PHRASE",terminology_id:{_type:"TERMINOLOGY_ID",value:"openehr"},code_string:$code}},
        careflow_step:{_type:"DV_CODED_TEXT",value:"Planned",
          defining_code:{_type:"CODE_PHRASE",terminology_id:{_type:"TERMINOLOGY_ID",value:"local"},code_string:"at0003"}}}
    | .content[0].instruction_details = {_type:"INSTRUCTION_DETAILS",activity_id:"activities[at0001]",
        instruction_id:{_type:"LOCATABLE_REF",namespace:"local",type:"INSTRUCTION",
          id:{_type:"OBJECT_VERSION_ID",value:$id},
          path:"/content[openEHR-EHR-INSTRUCTION.medication_order.v3]"}}' <<<"$action")"
  done 3<<'STEPS'
suspended resumed 530 suspended 50
active resumed 245 active 40
cancelled cancelled 528 cancelled 30
STEPS

  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$ehr"
  h_viewer_subject "the summary" "Synthetic objecting"
  assert_eq "200 Record/Summary" "$H_CODE $(h_viewer_prop .component)" "the summary"
  assert_eq "72 null" "$(h_viewer_prop '.props.summary.vitals.value[] | select(.vital == "pulse")
    | "\(.value | tonumber + 0) \(.summarised)"')" "the patient's own latest pulse"
  h_viewer_page "/patients/$ehr/medication"
  h_viewer_subject "the medication" "Synthetic objecting"
  assert_eq "200 Record/Medication" "$H_CODE $(h_viewer_prop .component)" "the medication page"
  assert_eq "528" "$(h_viewer_prop '.props.orders.value[] | select(.medication == "Synthetic cancelled") | .state.code')" \
    "the state of the cancelled order"
  assert_eq "none" "$(h_viewer_prop '.props.orders.value[] | select(.medication == "Synthetic kept") | .state // "none"')" \
    "the state of the order no action ended"
  assert_eq "245" "$(h_viewer_prop '.props.orders.value[] | select(.medication == "Synthetic resumed") | .state.code')" \
    "the state of the order that was suspended and goes on"
  h_viewer_page "/patients/$ehr/compositions/$(hv c_entry_foetus)"
  h_viewer_subject "the composition" "Synthetic objecting"
  assert_eq "foetus" "$(h_viewer_prop '.props.composition.value.document | fromjson | .content[0].subject.relationship.value')" \
    "the subject the reading view reads"
  h_viewer_page "/patients/$ehr/compositions/$(hv c_entry_mean)"
  assert_eq "146 PT24H" "$(h_viewer_prop '.props.composition.value.document | fromjson | .content[0].data.events[0]
    | "\(.math_function.defining_code.code_string) \(.width.value)"')" "the function and the width the reading view reads"
  echo "      the summary keeps the patient's own pulse, and the cancelled order carries its state"
  h_viewer_leave
  probe_done
}

# The recorded values on the viewer's record pages (#8171): a result below its
# limit of detection keeps its bound (RM 1.2.0 DV_QUANTIFIED.magnitude_status),
# a result that is a text is that text, and an absent one is its null flavour
# (ELEMENT.null_flavour), on the results, the summary and the document the
# reading view reads.
hospital_viewer_values() {
  probe "P-HOSP-VIEWER-VALUES" "$PROBE_WORKING" "server" "#8171" \
    "the viewer shows the bound of a result and of a vital sign, a result that is a text and why one is absent"
  local ehr file template lab vitals
  ehr="$(hv ehr_objecting)"
  for file in crates/openehr-its/tests/fixtures/sdk/laborbefund.opt corpus/templates/ckm/vital-signs.opt; do
    h_call 1 admin POST /definition/template/adl1.4 "@$file" "" application/xml
    [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the template $file"
  done
  lab="$(h_example Laborbefund | jq -c '
    def text($v): {_type:"DV_TEXT",value:$v};
    def result($name; $is): .items |= map(
      if .archetype_node_id == "at0024" then .value = text($name)
      elif .archetype_node_id == "at0001" then del(.value, .null_flavour) + $is
      else . end);
    .content[].data.events[].data.items |= [.[]
      | if .archetype_node_id == "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1" then
          result("Synthetic bounded"; {value:{_type:"DV_QUANTITY",magnitude_status:"<",magnitude:5,precision:1,units:"mg/L"}}),
          result("Synthetic text"; {value:text("Positive")}),
          result("Synthetic absent"; {null_flavour:{_type:"DV_CODED_TEXT",value:"no information",
            defining_code:{_type:"CODE_PHRASE",terminology_id:{_type:"TERMINOLOGY_ID",value:"openehr"},code_string:"271"}}})
        else . end]')"
  h_commit_values c_values_lab "$ehr" "$lab"
  # The medium example holds every vital sign of the template; a body
  # temperature below what the thermometer reads.
  template="$(curl -s -u "$BASIC" -H 'Accept: application/json' \
    "$H1$HB/definition/template/adl1.4/Vital%20signs/example?detail_level=medium")"
  vitals="$(jq -c '(.content[] | select(.archetype_node_id == "openEHR-EHR-OBSERVATION.body_temperature.v2")
      | .data.events[]) |= (.time.value = "2026-01-05T08:00:00Z"
      | (.data.items[] | select(.archetype_node_id == "at0004") | .value)
        = {_type:"DV_QUANTITY",magnitude_status:"<",magnitude:35,units:"Cel"})' <<<"$template")"
  h_commit_values c_values_vitals "$ehr" "$vitals"

  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$ehr/results"
  h_viewer_subject "the results" "Synthetic objecting"
  assert_eq "200 Record/Results" "$H_CODE $(h_viewer_prop .component)" "the results page"
  assert_eq "< 5 mg/L null 1" "$(h_viewer_result "Synthetic bounded")" "the bounded result"
  assert_eq "null null null Positive null" "$(h_viewer_result "Synthetic text")" "the text result"
  assert_eq "null null null no information null" "$(h_viewer_result "Synthetic absent")" "the absent result"
  h_viewer_page "/patients/$ehr"
  h_viewer_subject "the summary" "Synthetic objecting"
  assert_eq "< 35 Cel" "$(h_viewer_prop '.props.summary.vitals.value[] | select(.vital == "temperature") | "\(.bound) \(.value | tonumber + 0) \(.units)"')" \
    "the temperature on the summary"
  h_viewer_page "/patients/$ehr/compositions/$(hv c_values_lab)"
  h_viewer_subject "the composition" "Synthetic objecting"
  assert_eq "200 Record/Composition" "$H_CODE $(h_viewer_prop .component)" "the lab report's page"
  assert_eq "< 5 mg/L, Positive, no information" "$(h_viewer_prop '.props.composition.value.document | fromjson
    | [.. | objects | select(.archetype_node_id == "at0001" and ._type == "ELEMENT" and .name.value == "Messwert")
      | if .null_flavour then .null_flavour.value
        elif .value.magnitude_status then "\(.value.magnitude_status) \(.value.magnitude + 0) \(.value.units)"
        else .value.value end] | join(", ")')" "the values the reading view reads"
  echo "      the results, the summary and the reading view keep the bound, the text and the null flavour"
  h_viewer_leave
  probe_done
}

# The counts of the viewer's cohort page for the criteria `criteria`, a JSON
# array: each step's count as the page shows it, or the status it failed with.
h_viewer_counts() {
  local criteria="$1"
  h_viewer_page /queries/cohort -H 'Content-Type: application/json' -H 'Sec-Fetch-Site: same-origin' \
    --data "{\"criteria\":$criteria}"
  h_viewer_prop '[.props.steps[] | if .state == "failed" then "failed \(.failure.status)"
    elif .value.kind == "withheld" then "withheld" else "\(.value.kind) \(.value.n)" end] | join(", ")'
}

# The viewer's cohort counts (#8233): one patient of 30 with a result no other
# record holds, and one of 80 whose record has it of a donor. Of 65 and older nobody has the
# result, whatever age stands behind it, and the CDR withholds a count of one
# under its small-cell threshold of five.
hospital_viewer_cohort() {
  probe "P-HOSP-VIEWER-COHORT" "$PROBE_WORKING" "server" "#8233" \
    "the viewer counts a cohort by every age it names, and says when the CDR withholds a count"
  local lab result
  if [[ -z "$(hv ehr_young)" || -z "$(hv ehr_old)" ]]; then
    probe_fail "the patients of hospital_setup, each with an EHR" "P-HOSP-SETUP made none"
    probe_done
    return 0
  fi
  h_call 1 admin POST /definition/template/adl1.4 @crates/openehr-its/tests/fixtures/sdk/laborbefund.opt "" application/xml
  [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the laboratory template"
  lab="$(h_example Laborbefund | jq -c '.content[].data.events[] |= (.time.value = (now - 3600 | todate)
    | .data.items |= map(if .archetype_node_id == "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1" then
        .items |= map(if .archetype_node_id == "at0024" then .value = {_type:"DV_TEXT",value:"Synthetic cohort"}
          elif .archetype_node_id == "at0001" then del(.null_flavour)
            | .value = {_type:"DV_QUANTITY",magnitude:120,units:"mg/L"}
          else . end) else . end))')"
  h_commit_values c_cohort_lab "$(hv ehr_young)" "$lab"
  # The older one's record holds the result of a donor whom only a reference names.
  h_commit_values c_cohort_donor "$(hv ehr_old)" "$(jq -c --argjson p "$(j_party PERSON "$(hv person_piet)")" \
    '.content[].subject = {_type:"PARTY_IDENTIFIED",external_ref:$p}' <<<"$lab")"
  # The reads below say nothing over a record that is not there.
  if [[ "$PROBE_FAILED" -eq 1 ]]; then
    probe_done
    return 0
  fi

  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  result='{"kind":"result","analyte":"Synthetic cohort","above":"100","unit":"mg/L","days":30}'
  assert_eq "fewerThan 10, exactly 0, exactly 0" \
    "$(h_viewer_counts "[$result,{\"kind\":\"age\",\"years\":65},{\"kind\":\"age\",\"years\":18}]")" \
    "the result, of 65 and older, and of 18 and older"
  assert_eq "fewerThan 10, withheld" "$(h_viewer_counts "[$result,{\"kind\":\"age\",\"years\":18}]")" \
    "the result, of 18 and older"
  assert_eq "exactly 0" "$(h_viewer_counts '[{"kind":"age","years":120}]')" "an age nobody has"
  echo "      two ages count as both, a count of one is withheld and an age nobody has counts none"
  h_viewer_leave
  probe_done
}

# The rows of the viewer's builder for its query case `name`, with the values
# `parameters`: each row's texts `cells` selects, sorted, or why there are none.
h_viewer_built() {
  local name="$1" parameters="$2" cells="$3"
  h_viewer_page /queries/build -H 'Content-Type: application/json' -H 'Sec-Fetch-Site: same-origin' \
    --data "$(jq -c --arg n "$name" --argjson p "$parameters" --arg t ferroehr_two_observations.v1 \
      '{template:$t,aql:.[$n],parameters:($p + {template:$t}),page:0}' \
      app/ferroehr-viewer/tests/fixtures/built-queries.json)"
  h_viewer_prop "if .props.run.state == \"read\" then [.props.run.value.rows[] | $cells | map(. // \"-\" | tostring) | join(\"/\")]
    | sort | join(\", \") else \"failed \\(.props.run.failure.status)\" end"
}

# The queries the viewer's builder writes (#8233, #8196), as its page tests
# hold them, over a template with one observation under two names. Four
# documents: both entries, the second alone, two of the first, and a first
# about a donor whom only a reference names. Each fault of the query gives
# another number.
hospital_viewer_build() {
  probe "P-HOSP-VIEWER-BUILD" "$PROBE_WORKING" "server" "#8233 #8196" \
    "the viewer's builder reads two entries of one archetype apart, counts a document once and leaves a donor out"
  local example ehr fixtures=app/ferroehr-viewer/tests/fixtures
  ehr="$(hv ehr_built)"
  if [[ -z "$ehr" ]]; then
    probe_fail "the patients of hospital_setup, each with an EHR" "P-HOSP-SETUP made none"
    probe_done
    return 0
  fi
  h_call 1 admin POST /definition/template/adl1.4 "@$fixtures/two-observations.opt" "" application/xml
  [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the template with two observations"
  example="$(curl -s -u "$BASIC" -H 'Accept: application/json' \
    "$H1$HB/definition/template/adl1.4/ferroehr_two_observations.v1/example?detail_level=medium")"
  # The entries of a document, each `[name, value]`, from the example's first.
  h_built() {
    local name="$1" entries="$2" subject="${3:-null}"
    h_commit_values "$name" "$ehr" "$(jq -c --argjson e "$entries" --argjson s "$subject" '.content[0] as $entry
      | .content = [$e[] | . as [$name, $value] | $entry | .name = {_type:"DV_TEXT",value:$name}
        | .data.events |= .[0:1]
        | (.. | objects | select(.archetype_node_id? == "at0004") | .value) = {_type:"DV_TEXT",value:$value}
        | if $s then .subject = $s else . end]' <<<"$example")"
  }
  h_built c_built_both '[["Synthetic at rest","low"],["Synthetic after exercise","high"]]'
  h_built c_built_second '[["Synthetic after exercise","high"]]'
  h_built c_built_twice '[["Synthetic at rest","low"],["Synthetic at rest","low"]]'
  h_built c_built_donor '[["Synthetic at rest","low"]]' "$(jq -nc --argjson p "$(j_party PERSON "$(hv person_piet)")" \
    '{_type:"PARTY_IDENTIFIED",external_ref:$p}')"
  # The reads below say nothing over a record that is not there.
  if [[ "$PROBE_FAILED" -eq 1 ]]; then
    probe_done
    return 0
  fi

  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/queries/build?template=ferroehr_two_observations.v1"
  h_viewer_whole Queries/Build "the builder over the template"
  assert_eq "$(jq -c '[.points[] | [.root.predicate, .path]]' "$fixtures/two-observations.json")" \
    "$(h_viewer_prop '[.props.built.value.points[] | [.root.predicate, .path]] | tojson')" "the points the builder offers"
  assert_eq "low, low, low" "$(h_viewer_built "probe: one of two entries" '{}' '[.[1]]')" \
    "the entry at rest: once of both, twice of its own document, none of the donor or of the exercise"
  assert_eq "-/high, low/-, low/-, low/high" "$(h_viewer_built "probe: both entries" '{}' '[.[1], .[3]]')" \
    "both entries, each in its own column"
  assert_eq "event, event, event, event" "$(h_viewer_built "probe: the kind of the document" '{"v1":"\"433\""}' '[.[1]]')" \
    "the category of the four documents, asked for by its code"
  assert_eq 3 "$(h_viewer_built "probe: either entry counted" '{"v1":"low","v2":"high"}' '[.[0]]')" \
    "the documents with one of the two entries"
  assert_eq 2 "$(h_viewer_built "probe: one entry counted" '{"v1":"low"}' '[.[0]]')" "the documents with the entry at rest"
  assert_eq 3 "$(h_viewer_built "probe: everyone counted" '{"v1":"low"}' '[.[0]]')" "the same with the donor's"
  echo "      the builder tells the two entries apart, counts each document once and leaves the donor out"
  h_viewer_leave
  probe_done
}

# Sends the form or the method `args` to the viewer's `path` as the signed-in
# user: its status in H_CODE and the page it goes to, without the viewer's
# address, in H_TO.
h_viewer_send() {
  local path="$1" answer
  shift
  answer="$(curl -s -o /dev/null -w '%{http_code} %{redirect_url}' -c "$HS_JAR" -b "$HS_JAR" \
    -H 'Sec-Fetch-Site: same-origin' "$@" "$(h_viewer)$path")"
  H_CODE="${answer%% *}"
  H_TO="${answer#* }"
  H_TO="${H_TO#"$(h_viewer)"}"
}

# Asserts that the page h_viewer_page read is `component`, answered `200` with
# no part the CDR refused or failed. A failed part is printed by its place,
# its kind and its status alone.
h_viewer_whole() {
  local component="$1" what="$2" failed
  assert_eq "200 $component" "$H_CODE $(h_viewer_prop .component)" "$what"
  failed="$(jq -r '[.props | paths(objects | select(.state? == "failed")) as $at
    | "\($at | map(tostring) | join(".")): \(getpath($at).failure | tostring)"] | join(", ")' <<<"$H_BODY" 2>/dev/null || echo "no page to read")"
  assert_eq "" "$failed" "$what: the parts the CDR refused or failed"
}

# Asserts that the page h_viewer_page read is `component`, answered `200`, and
# that the CDR answered each of its parts `parts`. The header of a record page is
# none of them: the CDR answers it to an administrator alone (#8277).
h_viewer_parts() {
  local component="$1" what="$2" part
  shift 2
  assert_eq "200 $component" "$H_CODE $(h_viewer_prop .component)" "$what"
  for part in "$@"; do
    assert_eq "$part: read" "$(jq -r --arg p "$part" '.props[$p] | "\($p): \(.state)"
      + (if .state == "failed" then " \(.failure.kind) \(.failure.status)" else "" end)' <<<"$H_BODY" 2>/dev/null)" "$what"
  done
}

# Ends the probe of a signed-in user where an assertion failed, so what follows
# from the first failure is not told as more of them.
h_viewer_stop() {
  [[ "$PROBE_FAILED" -eq 1 ]] || return 1
  h_viewer_leave
  probe_done
}

# Saves the form of the composition version `uid` of the EHR `ehr` in the
# viewer, in the lifecycle state `state` and with the temperature `magnitude`,
# every other input as the edit page filled it.
h_viewer_amend() {
  local ehr="$1" uid="$2" state="$3" magnitude="$4"
  h_viewer_page "/patients/$ehr/compositions/$uid/edit"
  h_viewer_parts Record/CompositionEdit "the edit form of a composition" version form
  [[ "$PROBE_FAILED" -eq 1 ]] && return 0
  jq -c --arg s "$state" --arg m "$magnitude" '{changeType: "250", lifecycle: $s, reason: "Synthetic correction",
    values: (.props.form.value.filled
      + {"vital_signs2/body_temperature/any_event:0/temperature|magnitude": $m})}' <<<"$H_BODY" > "$HS_JAR.form"
  h_viewer_send "/patients/$ehr/compositions/$uid" -X PUT -H 'Content-Type: application/json' --data-binary "@$HS_JAR.form"
}

# The lifecycle state and the first temperature of the composition version
# `uid` of the EHR `ehr`, as the CDR answers its ORIGINAL_VERSION.
h_stored_state() {
  local ehr="$1" uid="$2"
  h_call 1 p:carla GET "/ehr/$ehr/versioned_composition/${uid%%::*}/version/$uid" "" TREAT
  jq -r '"\(.lifecycle_state.defining_code.code_string) \([.data.content[]
    | select(.archetype_node_id == "openEHR-EHR-OBSERVATION.body_temperature.v2") | .data.events[0].data.items[]
    | select(.archetype_node_id == "at0004") | .value.magnitude + 0][0])"' <<<"$H_BODY" 2>/dev/null
}

# The precision of each quantity of the composition h_call read, by its unit.
h_precisions() {
  jq -r '[.. | objects | select(._type == "DV_QUANTITY") | "\(.units) \(.precision)"] | join(", ")' <<<"$H_BODY" 2>/dev/null
}

# The composition form of the viewer (#8234): a corrected draft stays a draft
# until somebody completes it (RM 1.2.0 common, Version Lifecycle; ITS-REST
# 1.1.0 overview, openehr-version). A new composition holds the care setting a
# person picked, and as its composer the PERSON of the professional, whose name
# there is not the one in their token (#8238). The viewer asks for the scopes the
# FerroSMART overlay gives it.
hospital_viewer_form() {
  probe "P-HOSP-VIEWER-FORM" "$PROBE_WORKING" "server" "#8234 #8238 #8179" \
    "a draft corrected in the viewer stays a draft until it is completed there, and a new composition names the PERSON who wrote it and the decimals they typed"
  local ehr draft uid
  ehr="$(hv ehr_objecting)"
  h_call 1 admin POST /definition/template/adl1.4 @corpus/templates/ckm/vital-signs.opt "" application/xml
  [[ "$H_CODE" = 201 || "$H_CODE" = 409 ]] || h_fail_call "the vital signs template"
  draft="$(curl -s -u "$BASIC" -H 'Accept: application/json' \
    "$H1$HB/definition/template/adl1.4/Vital%20signs/example?detail_level=medium")"
  H_LIFECYCLE=553 h_commit_values c_draft "$ehr" "$draft"
  uid="$(hv c_draft)"
  if [[ "$PROBE_FAILED" -eq 1 ]]; then
    probe_done
    return 0
  fi
  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_amend "$ehr" "$uid" 553 37.9
  h_viewer_stop && return 0
  assert_eq "553 532 801" "$(h_viewer_prop '.props.version.value.nextStates | join(" ")')" "the states a draft may have next"
  h_viewer_stop && return 0
  uid="${uid%::*}::2"
  assert_eq "302 /patients/$ehr/compositions/$uid" "$H_CODE $H_TO" "the viewer saves the corrected draft"
  h_viewer_stop && return 0
  assert_eq "553 37.9" "$(h_stored_state "$ehr" "$uid")" "the corrected draft is a draft"
  h_viewer_stop && return 0
  h_viewer_amend "$ehr" "$uid" 532 38.1
  h_viewer_stop && return 0
  uid="${uid%::*}::3"
  assert_eq "302 /patients/$ehr/compositions/$uid" "$H_CODE $H_TO" "the viewer completes the draft"
  h_viewer_stop && return 0
  assert_eq "532 38.1" "$(h_stored_state "$ehr" "$uid")" "the completed draft is complete"
  h_viewer_stop && return 0

  h_viewer_page "/patients/$ehr/compositions/new?template=Vital%20signs"
  h_viewer_parts Record/NewComposition "the form of a new composition" composer templates form
  h_viewer_stop && return 0
  assert_eq "Dr. Carla Smit" "$(h_viewer_prop .props.composer.value)" "the composer the form names"
  h_viewer_stop && return 0
  jq -nc '{template: "Vital signs", start: "2026-01-05T09:00:00Z", setting: "228", values: {
    "vital_signs2/body_temperature/any_event:0/temperature|magnitude": "37.0",
    "vital_signs2/body_temperature/any_event:0/temperature|units": "Cel",
    "vital_signs2/pulse_heart_beat/any_event:0/rate|magnitude": "72",
    "vital_signs2/pulse_heart_beat/any_event:0/rate|units": "/min"}}' > "$HS_JAR.form"
  h_viewer_send "/patients/$ehr/compositions/new" -H 'Content-Type: application/json' --data-binary "@$HS_JAR.form"
  uid="${H_TO##*/}"
  assert_eq "302 yes" "$H_CODE $([[ "$uid" == *::*::1 ]] && echo yes || echo no)" "the viewer commits a new composition"
  h_viewer_stop && return 0
  h_call 1 p:carla GET "/ehr/$ehr/composition/$uid" "" TREAT
  assert_eq "200 228 Dr. Carla Smit $(hv person_carla)" "$H_CODE $(jq -r '"\(.context.setting.defining_code.code_string) \(.composer.name) \(.composer.external_ref.id.value)"' <<<"$H_BODY" 2>/dev/null)" \
    "the composition holds the setting picked and the PERSON as its composer"
  h_viewer_stop && return 0
  # RM 1.2.0 DV_QUANTITY.precision: the template takes one decimal of a
  # temperature and none of a pulse (#8179).
  assert_eq "Cel 1, /min 0" "$(h_precisions)" "each number is stored with the decimals typed"
  h_viewer_stop && return 0
  h_viewer_amend "$ehr" "$uid" 532 38.25
  h_viewer_stop && return 0
  assert_eq no "$([[ "$H_TO" == *::2 ]] && echo yes || echo no)" "the viewer refuses more decimals than the template takes"
  h_viewer_stop && return 0
  h_viewer_amend "$ehr" "$uid" 532 38
  h_viewer_stop && return 0
  uid="${uid%::*}::2"
  assert_eq "302 /patients/$ehr/compositions/$uid" "$H_CODE $H_TO" "the viewer saves a number of fewer decimals"
  h_viewer_stop && return 0
  h_call 1 p:carla GET "/ehr/$ehr/composition/$uid" "" TREAT
  assert_eq "Cel null, /min 0" "$(h_precisions)" "a number of fewer decimals states no precision"
  echo "      the draft stayed 553 through a correction and is 532 once completed; the new composition names the PERSON"
  h_viewer_leave
  probe_done
}

# A FOLDER `name` over the folder `below`, a JSON value.
j_folder() {
  local name="$1" below="$2"
  jq -nc --arg n "$name" --argjson f "$below" '{_type: "FOLDER", name: {_type: "DV_TEXT", value: $n},
    archetype_node_id: "openEHR-EHR-FOLDER.generic.v1"} + (if $f then {folders: [$f]} else {} end)'
}

# A save of the viewer keeps the lifecycle state of the version it replaces
# (#8253): a folder of an incomplete directory is renamed, and the directory
# stays incomplete. ITS-REST 1.1.0 answers no version of a directory, so the
# viewer reads its state with AQL.
hospital_viewer_states() {
  probe "P-HOSP-VIEWER-STATES" "$PROBE_WORKING" "server" "#8253" \
    "a folder renamed in the viewer leaves an incomplete directory incomplete"
  local ehr uid
  ehr="$(hv ehr_objecting)"
  H_LIFECYCLE=553 h_call 1 p:carla POST "/ehr/$ehr/directory" "$(j_folder root "$(j_folder "Synthetic letters" null)")" TREAT
  h_assert_code 201 "an incomplete directory"
  uid="$(h_version)"
  if [[ "$PROBE_FAILED" -eq 1 ]]; then
    probe_done
    return 0
  fi
  if ! h_viewer_sign_in carla; then
    probe_fail "Dr. Smit signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi
  h_viewer_page "/patients/$ehr/directory/edit"
  h_viewer_parts Record/DirectoryEdit "the directory editor" directory states
  h_viewer_stop && return 0
  assert_eq "553" "$(h_viewer_prop .props.states.value.lifecycle)" "the state the editor names"
  h_viewer_stop && return 0
  jq -nc --arg v "$uid" '{version: $v, folders: [{key: "0", name: "Synthetic letters renamed", depth: 1}],
    reason: "Synthetic rename"}' > "$HS_JAR.form"
  h_viewer_send "/patients/$ehr/directory" -X PUT -H 'Content-Type: application/json' --data-binary "@$HS_JAR.form"
  assert_eq "302 /patients/$ehr/directory" "$H_CODE $H_TO" "the viewer saves the renamed folder"
  h_viewer_stop && return 0
  h_viewer_page "/patients/$ehr/directory/edit"
  assert_eq "2 553 Synthetic letters renamed" \
    "$(h_viewer_prop '"\(.props.directory.value.number) \(.props.states.value.lifecycle) \(.props.directory.value.folders[1].name)"')" \
    "the second version is incomplete and holds the new name"
  echo "      the directory: version $(h_viewer_prop .props.directory.value.number), state $(h_viewer_prop .props.states.value.lifecycle)"
  h_viewer_leave
  probe_done
}

# The viewer's pages over the routes FerroEHR serves beside the openEHR API,
# below extensions/v1 (#8140): a template's ADL 2 form, the legal marks and a
# record's access log. The administrator Hans opens them, and the CDR is asked
# what each write stored. An ADL 2 archetype goes in and comes back by the
# template address of ITS-REST (#8418). The CDR's operator deletes a template
# and a stored query version with a command (#8418), and the running server
# answers neither after it.
hospital_viewer_extensions() {
  probe "P-HOSP-VIEWER-EXTENSIONS" "$PROBE_WORKING" "server" "#8140" \
    "the viewer reads and writes the legal marks and reads the access log, an archetype is kept as it was sent, and what the operator deletes is gone"
  local archetype="openEHR-EHR-COMPOSITION.cnf_encounter.v1.0.0" source="corpus/fixtures/adl2/archetype/cnf_encounter.adls"
  local template="IDCR - Procedures List.v1" query="org.example.probe::operator_delete" marked eva uid lab
  h_call 1 admin POST /definition/template/adl1.4 "@$H_OPTS/$template.opt" "" application/xml
  [[ "$H_CODE" = 201 ]] || h_fail_call "the template the operator deletes"
  h_call 1 admin PUT "/definition/query/$query/1.0.0" "SELECT e/ehr_id/value FROM EHR e" "" text/plain
  [[ "$H_CODE" = 200 ]] || h_fail_call "the stored query the operator deletes"
  h_call 1 admin POST /definition/template/adl2 "@$source" "" text/plain
  h_assert_code 201 "an ADL 2 archetype is uploaded"
  curl -s -o "$PROBE_TMP/archetype.adls" -H "Authorization: $(h_auth admin)" -H 'Accept: text/plain' \
    "$(h_base 1)$HB/definition/template/adl2/$archetype"
  assert_eq yes "$(cmp -s "$source" "$PROBE_TMP/archetype.adls" && echo yes || echo no)" "the CDR answers the archetype as it was sent"
  if ! h_viewer_sign_in hans; then
    probe_fail "the administrator signed in to the viewer" "the sign-in stopped"
    probe_done
    return 0
  fi

  h_viewer_page /templates/upload
  h_viewer_whole TemplateUpload "the upload form of a template"
  lab="$(jq -rn --arg t "$H_T_LAB" '$t|@uri')"
  h_viewer_page "/templates/$lab/source?format=adl2"
  assert_eq "200 Template read adl2" \
    "$H_CODE $(h_viewer_prop .component) $(h_viewer_prop .props.template.source.state) $(h_viewer_prop .props.template.source.value.format)" \
    "an ADL 1.4 template in its ADL 2 form"
  h_operate "the operator deletes a template" definitions delete-template "$template" </dev/null
  h_call 1 admin GET "/definition/template/adl1.4/$(jq -rn --arg t "$template" '$t|@uri')"
  h_assert_code 404 "the deleted template"
  h_operate "the operator deletes a stored query version" definitions delete-query "$query" 1.0.0 </dev/null
  h_call 1 admin GET "/definition/query/$query/1.0.0"
  h_assert_code 404 "the deleted query version"

  marked="$(hv ehr_restricted)"
  h_viewer_page "/patients/$marked/legal-marks"
  h_viewer_whole Record/LegalMarks "the legal marks of the restricted record"
  assert_eq "1 gdpr-18-1-a" \
    "$(h_viewer_prop '.props.restrictions.value | "\(length) \(.[0].ground)"')" "its restriction of processing"
  h_viewer_send "/patients/$marked/legal-marks/restriction/lift" --data-urlencode covers=
  assert_eq "302 /patients/$marked/legal-marks" "$H_CODE $H_TO" "the viewer lifts the restriction"
  h_call 1 admin GET "$HX/admin/restriction?ehr_id=$marked"
  assert_eq "200 1 true" "$H_CODE $(jq -r '"\(.restrictions | length) \(.restrictions[0].lifted_at != null)"' <<<"$H_BODY" 2>/dev/null)" \
    "the register keeps the lifted request (GDPR Art. 18(3))"
  h_viewer_send "/patients/$marked/legal-marks/restriction" --data-urlencode covers= --data-urlencode ground=gdpr-18-1-a
  assert_eq "302 /patients/$marked/legal-marks" "$H_CODE $H_TO" "the viewer places the restriction again"
  h_viewer_page "/patients/$marked/legal-marks"
  h_viewer_whole Record/LegalMarks "the legal marks after the restriction was placed in the viewer"
  h_viewer_page "/patients/$marked/access-log"
  h_viewer_whole Record/AccessLog "the access log of the restricted record"
  marked="$(hv ehr_unqueryable)"
  h_viewer_send "/patients/$marked/legal-marks/objection" -X POST
  assert_eq "302 /patients/$marked/legal-marks" "$H_CODE $H_TO" "the viewer records an objection to research"
  h_call 1 admin GET "$HX/admin/research-objection?ehr_id=$marked"
  assert_eq "200 true" "$H_CODE $(jq -r '.objected // empty' <<<"$H_BODY" 2>/dev/null)" "the CDR holds the objection"

  eva="$(hv ehr_eva)"
  h_viewer_page "/patients/$eva/access-log"
  h_viewer_whole Record/AccessLog "the access log of a record"
  uid="$(h_viewer_prop '.props.log.value.rows[0].uid')"
  assert_eq yes "$([[ -n "$uid" ]] && echo yes || echo no)" "the access log lists a record"
  h_viewer_page "/patients/$eva/access-log/$(jq -rn --arg u "$uid" '$u|@uri')"
  h_viewer_whole Record/AccessLogEntry "one record of the access log"
  h_viewer_leave
  probe_done
}

# Reads the access log of the EHR `ehr` with AQL as `who`, through instance `n`.
h_log_of() {
  local n="$1" who="$2" ehr="$3"
  h_call "$n" "$who" POST "/query/aql?ehr_id=$ehr" "$(jq -nc --arg e "$ehr" \
    '{q: "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/ehr_id/value = $ehr", fetch: 1000, query_parameters: {ehr: $e}}')"
}

hospital_log() {
  local eva
  eva="$(hv ehr_eva)"
  # The drain writes each entry after its response.
  sleep 3
  probe "P-HOSP-LOG-ENTRIES" "$PROBE_WORKING" "server" "#5626 #5627 #5633 #5636" \
    "every access and refusal of the scenario wrote exactly one access-log entry with its outcome"
  h_check_log
  probe_done

  probe "P-HOSP-LOG-VIEWS" "$PROBE_WORKING" "server" "#5633" \
    "Eva reads her own log without the withheld roles; Hans reads every entry in full; a clinician reads none"
  h_log_of 2 "pt:eva:$eva" "$eva"
  h_assert_code 200 "Eva reads her access log: ${H_BODY:0:200}"
  local mine
  mine="$(jq -c '{entries: [.rows[]?[0]]}' <<<"$H_BODY")"
  assert_contains "$(jq -r '[.entries[]?.accessor.kind.value] | unique | join(",")' <<<"$mine")" "person" \
    "Eva's log names the professionals who read her record"
  assert_eq 0 "$(jq '[.entries[]? | select(.accessor.kind.value == "person") | .accessor.roles // empty] | length' \
    <<<"$mine")" "Eva's view withholds the roles of a person (EHDS Art. 9(3))"
  assert_eq 0 "$(jq '[.entries[]? | select(.link != null or .credential != null)] | length' <<<"$mine")" \
    "Eva's view carries no link and no credential"
  h_whole_log p:hans "l/ehr_id/value = '$eva'"
  h_assert_code 200 "Hans reads the log"
  # Dr. Jansen's reads in P-HOSP-ABAC-CARE, selected by the PERSON the login
  # binding bound her to, so the entry read does not depend on who read Eva's
  # record last. She reads through the app, so her kind is the delegated one.
  assert_contains "$(jq -c --arg p "$(hv person_anna)" '[.rows[]?[0]
    | select(((.accessor.party.external_ref.id.value // "") | ascii_downcase) == ($p | ascii_downcase))
    | .accessor.roles // empty][0]' <<<"$H_BODY")" "CLINICIAN" "Hans's full view carries the roles"
  h_log_of 2 "pt:eva:$eva" "$(hv ehr_gina)"
  h_assert_code 403 "Eva reads Gina's log"
  h_whole_log p:anna "l/ehr_id/value = '$eva'" TREAT
  h_assert_code 403 "Dr. Jansen reads the review"
  probe_done

  probe "P-HOSP-LOG-CHAINS" "$PROBE_WORKING" "server" "#5610" \
    "the access log and the system chain both instances appended to verify"
  local container out
  for container in ferroehr ferroehr-2; do
    out="$(hdc exec -T "$container" /usr/local/bin/ferroehr access-log verify 2>&1)"
    assert_contains "$out" "checkpoint" "$container verifies the access log: ${out:0:300}"
    assert_eq 0 "$(grep -cE '^(chain|imported) finding' <<<"$out")" "$container finds no damage: ${out:0:300}"
  done
  hdc exec -T ferroehr /usr/local/bin/ferroehr audit-chain seal >/dev/null 2>&1
  out="$(hdc exec -T ferroehr-2 /usr/local/bin/ferroehr audit-chain verify 2>&1)"
  assert_contains "$out" "the system chain verifies" "$(replica_findings "$out")"
  probe_done
}

# ── The same care relationships under the default pixm subject index ─────────

# Feeds the patient `mrn` of the quickstart's source domain to FerroPIX, as
# the hospital's ADT system does (IHE ITI-104).
pix_feed() {
  local mrn="$1" token
  token="$(curl -s -H 'Host: localhost:8180' -d grant_type=client_credentials \
    -d client_id=quickstart-source -d client_secret=hospital -d scope=system/Patient.cud \
    "$H_ISSUER_HTTP/quickstart/token" | jq -r '.access_token // empty')"
  curl -s -o /dev/null -w '%{http_code}' -X PUT -H 'Host: localhost:8090' \
    -H "Authorization: Bearer $token" -H 'Content-Type: application/fhir+json' \
    "http://localhost:${FERROEHR_PIX_PORT}/fhir/Patient?identifier=urn:oid:2.999.1.1%7C$mrn" \
    --data-binary "{\"resourceType\":\"Patient\",\"identifier\":[{\"system\":\"urn:oid:2.999.1.1\",\"value\":\"$mrn\"}],\"name\":[{\"family\":\"Visser\",\"given\":[\"Eva\"]}]}"
}

# The care-relationship and representation assertions again on a stack with
# the quickstart's default subject index, where the EHR_STATUS carries the
# FerroPIX pseudonym and Eva's PERSON declares it (#5634).
hospital_pixm() {
  unset FERROEHR_EHR_INDEX
  # FerroEHR serves TLS in this leg (hospital_pix_up), so the base FerroSMART
  # names in `aud` and its picker reads is the https one.
  # shellcheck disable=SC2034 # HS_BASE is read by the hs_ helpers in hospital_smart.sh
  HS_BASE="https://localhost:8080/ferroehr/rest/openehr/v1"
  hospital_files
  probe "P-HOSP-PIXM-BOOT" "$PROBE_WORKING" "deployment" "#5610" \
    "the stack boots again with the default pixm subject index and the portal issuer"
  if ! hospital_up urn:oid:2.999.7.1 || ! hospital_pix_up; then
    probe_fail "two serving instances on pixm" "$(replica_state "${HOSPITAL_FILES[@]}")"
    h_boot_log
    hospital_pix_down
    probe_done
    return 0
  fi
  probe_done

  probe "P-HOSP-PIXM-SETUP" "$PROBE_WORKING" "server" "#5610 #5731" \
    "Dr. Jansen, Cardiology, Eva under its care, Frank her representative and Eva's EHR through FerroPIX"
  local role
  for role in CLINICIAN ADMIN PATIENT; do hs_role "$role"; done
  hs_user anna Anna Jansen CLINICIAN
  hs_user controller Ferro EHR ADMIN
  hs_user eva Eva Visser PATIENT
  hs_user frank Frank Visser PATIENT
  h_scim_client_grants || h_fail_call "the SCIM client's role ceiling and care-team grant"
  scim_user 1 anna "Dr. Anna Jansen" CLINICIAN || h_fail_call "SCIM creates anna"
  scim_user 2 controller "Ferro EHR" || h_fail_call "SCIM creates the controller's administrator"
  h_party cardiology group "$(j_named_party GROUP Cardiology)" || h_fail_call "the Cardiology team"
  h_hospital || h_fail_call "the controller, which the SCIM client acts for"
  h_facts_role anna PHYSICIAN || h_fail_call "Dr. Jansen's role"
  h_party role_controller_policy role "$(j_role "controller administrator" PERSON "$(hv person_controller)" \
    "$(j_capability "$(j_operation write_access_policy)")")" || h_fail_call "the controller's policy grant"
  h_relate 2 admin person "$(hv person_anna)" \
    "[$(j_care member_of PERSON "$(hv person_anna)" GROUP "$(hv cardiology)" "$(j_dates "$(h_day -30)")")]" \
    || h_fail_call "Dr. Jansen joins Cardiology"
  # In the patient template, whose details carry the record_subject she
  # declares below (#5634).
  h_patient_template_person person_eva "Eva Visser" eva || h_fail_call "Eva's PERSON"
  h_care care_eva_cardiology 1 admin "$(j_care_of "$(hv person_eva)" GROUP "$(hv cardiology)" \
    "$(j_dates "$(h_day -10)" "$(h_day 30)")")" || h_fail_call "Eva's admission"
  h_patient_person person_frank "Frank Visser" frank || h_fail_call "Frank's PERSON"
  h_care representation_frank 2 admin "$(j_represents "$(hv person_frank)" "$(hv person_eva)" \
    "$(j_dates "$(h_day -365)")")" || h_fail_call "Frank represents Eva"
  local fed
  fed="$(pix_feed eva-0001)"
  [[ "$fed" = 200 || "$fed" = 201 ]] || probe_fail "200 or 201 for the ITI-104 feed of Eva" "$fed"
  # The hospital asks FerroPIX for Eva's pseudonym in the clinical domain
  # (IHE ITI-83), which her EHR_STATUS names, as deploy/hosted's seed does.
  local consumer pseudonym
  consumer="$(curl -s -H 'Host: localhost:8180' -d grant_type=client_credentials -d client_id=ferroehr \
    -d client_secret=quickstart -d scope=system/Patient.rs "$H_ISSUER_HTTP/quickstart/token" \
    | jq -r '.access_token // empty')"
  pseudonym="$(curl -s -H 'Host: localhost:8090' -H "Authorization: Bearer $consumer" \
    -H 'Accept: application/fhir+json' \
    "http://localhost:${FERROEHR_PIX_PORT}/fhir/Patient/\$ihe-pix?sourceIdentifier=urn:oid:2.999.1.1%7Ceva-0001&targetSystem=urn:oid:2.999.7.1" \
    | jq -r '[.. | objects | select(.system? == "urn:oid:2.999.7.1") | .value] | first // empty')"
  [[ -n "$pseudonym" ]] || probe_fail "Eva's pseudonym from FerroPIX" "none"
  # Her PERSON declares the pseudonym, so her EHR reaches its care and
  # representation (#5634).
  h_declare_subject 1 admin "$(hv person_eva)" urn:oid:2.999.7.1 "$pseudonym" \
    || h_fail_call "Eva's PERSON declares her pseudonym"
  h_call 1 admin POST /ehr "$(jq -nc --arg p "$pseudonym" '{_type:"EHR_STATUS",
    archetype_node_id:"openEHR-EHR-EHR_STATUS.generic.v1",name:{_type:"DV_TEXT",value:"EHR status"},
    archetype_details:{_type:"ARCHETYPED",rm_version:"1.1.0",
      archetype_id:{_type:"ARCHETYPE_ID",value:"openEHR-EHR-EHR_STATUS.generic.v1"}},
    subject:{_type:"PARTY_SELF",external_ref:{_type:"PARTY_REF",namespace:"urn:oid:2.999.7.1",type:"PERSON",
      id:{_type:"HIER_OBJECT_ID",value:$p}}},
    is_queryable:true,is_modifiable:true}')"
  hv_set ehr_eva "$(jq -r '.ehr_id.value // empty' <<<"$H_BODY")"
  [[ "$H_CODE" = 201 ]] || h_fail_call "Eva's EHR, its subject resolved through FerroPIX"
  [[ -n "$(hv ehr_eva)" ]] && hs_subject "$(hv ehr_eva)" "$pseudonym"
  h_call 1 admin POST /definition/template/adl1.4 "@$H_OPTS/Vital Signs Encounter (Composition).opt" "" application/xml
  local eva
  eva="$(hv ehr_eva)"
  h_commit c_vitals 2 p:anna "$eva" "$H_T_VITALS" || h_fail_call "the vital signs"
  hospital_pix_patients
  H_IF_NONE_MATCH='*' h_call 1 p:controller PUT "$HX/admin/access_policy" "$(j_policy)"
  [[ "$H_CODE" = 201 ]] || h_fail_call "the controller's ACCESS_POLICY"
  probe_done

  probe "P-HOSP-PIXM-CARE" "$PROBE_WORKING" "server" "#5634" \
    "under pixm, Dr. Jansen reads the record of the patient she treats, on both instances"
  h_read 2 p:anna "$eva" c_vitals TREAT 200 "" "Dr. Jansen under pixm (#5634)"
  h_read 1 p:anna "$eva" c_vitals TREAT 200 "" "Dr. Jansen under pixm on the other instance (#5634)"
  probe_done

  probe "P-HOSP-PIXM-REPRESENTATIVE" "$PROBE_WORKING" "server" "#5634 #5633" \
    "under pixm, Frank reads Eva's record as her representative"
  h_read 1 "pt:frank:$eva" "$eva" c_vitals "" 200 "" "Frank under pixm (#5634, #5633)"
  probe_done

  hospital_pix_merge
  hospital_pix_down
}

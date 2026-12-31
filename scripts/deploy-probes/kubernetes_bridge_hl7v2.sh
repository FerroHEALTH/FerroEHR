#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The HL7 v2 family of the Kubernetes probe (#8475): a sender in the cluster
# reaches FerroBRIDGE's MLLP listener through the Service `bridge.hl7v2.enabled`
# renders, and one laboratory result ends in the patient's record.
#
# The pieces are the ones a site connects:
#
#   - the CDR, FerroTERM and FerroBRIDGE of this chart, FerroBRIDGE with its
#     state store on the probe's PostgreSQL;
#   - FerroPIX as a release of its own, from kubernetes_ehr_index.sh, with
#     FerroBRIDGE as the source of the hospital's patients;
#   - FerroBRIDGE's grant in the CDR, an AGENT and the ROLE it performs, written
#     by the administrator over the Demographic API;
#   - the sender, added at FerroBRIDGE's operator API as the book shows it.
#
# FerroBRIDGE reads the metadata of its callers' issuer at boot and accepts a
# plain-http issuer on loopback alone (RFC 8414 §2), so the probe patches the
# development issuer into its pod. The chart has no key for a second container.
#
# The patient, the hospital and every number are invented, the OIDs lie under
# 2.999, and the two messages are the ones of FerroBRIDGE's own tutorial
# (https://ferrobridge.eu/docs/tutorials/first-hl7v2-message.html).
#
# Sourced by scripts/deploy-probe-k8s.sh after kubernetes.sh and
# kubernetes_ehr_index.sh; never run directly. No openEHR specification governs
# deployment: our own design.

K8S_HL7="$K8S_BRIDGE-hl7v2"
K8S_HL7_PORT=2575
K8S_HL7_SENDER_LABEL="ferroehr.probe/sender=laboratory"
K8S_HL7_STATE_SECRET="probe-ferrobridge-state"
K8S_HL7_OPERATOR_SECRET="probe-ferrobridge-operator"
K8S_HL7_OPERATOR="operator"
K8S_HL7_FACILITY_ISSUER="urn:oid:2.999.7.2"
K8S_HL7_FACILITY="EXAMPLE"
K8S_HL7_PROFESSIONAL_ISSUER="urn:oid:2.999.8"
K8S_HL7_FORWARD_PORT="${PROBE_K8S_BRIDGE_PORT:-18095}"
K8S_HL7_PF_PID=""

# The registration of the invented patient, and a glucose of 5.4 mmol/L.
K8S_HL7_ADT='MSH|^~\&|ADT|EXAMPLE|EHR|EXAMPLE|20261201090000+0100||ADT^A04^ADT_A01|PROBE-ADT-1|P|2.5.1
EVN||20261201090000+0100
PID|1||PROBE-HL7-A^^^&2.999.1.1&ISO^PI||Voorbeeld^Anna^^^^^L||19800101|F
PV1|1|O'
K8S_HL7_ORU='MSH|^~\&|LAB|EXAMPLE|EHR|EXAMPLE|20261201110000+0100||ORU^R01^ORU_R01|PROBE-LAB-1|P|2.5.1
PID|1||PROBE-HL7-A^^^&2.999.1.1&ISO^PI||Voorbeeld^Anna^^^^^L||19800101|F
ORC|RE|PROBE-PLC-1|PROBE-FIL-1
OBR|1|PROBE-PLC-1|PROBE-FIL-1|2345-7^Glucose^LN|||20261201100000+0100|||||||||DR-1^Dokter^Dana^^^^^^&2.999.8&ISO||||||20261201110000+0100||LAB|F
OBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L^mmol/L^UCUM|3.9-5.8|N|||F||||||||20261201103000+0100'

# FerroBRIDGE's state database on the probe's PostgreSQL, created afresh
# because its keys are, and the Secrets of its DSN and of its operator's
# password hash, which is the published development hash of $K8S_AUTH_VALUES.
k8s_hl7_inputs() {
  local password hash
  password="$(openssl rand -hex 16)" || return 1
  # shellcheck disable=SC2016 # the $ is of the hash, not a variable
  hash="$(sed -n 's/^    clinician: "\(\$argon2id[^"]*\)"$/\1/p' "$K8S_AUTH_VALUES")"
  [[ -n "$hash" ]] || return 1
  docker compose -p "$COMPOSE_PROJECT" exec -T ferroehr-postgres \
    psql -v ON_ERROR_STOP=1 -v state_password="$password" -U postgres -d postgres >/dev/null 2>&1 <<'SQL' || return 1
SELECT 'CREATE ROLE ferrobridge LOGIN'
  WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferrobridge') \gexec
ALTER ROLE ferrobridge PASSWORD :'state_password';
DROP DATABASE IF EXISTS ferrobridge WITH (FORCE);
CREATE DATABASE ferrobridge OWNER ferrobridge;
SQL
  kc delete secret "$K8S_HL7_STATE_SECRET" "$K8S_HL7_OPERATOR_SECRET" --ignore-not-found >/dev/null 2>&1
  # The keys the chart generated for an earlier run belong to the dropped database.
  kc delete secret "$K8S_BRIDGE-state-seal" "$K8S_BRIDGE-state-numbers" --ignore-not-found >/dev/null 2>&1
  kc create secret generic "$K8S_HL7_STATE_SECRET" \
    --from-literal=url="postgres://ferrobridge:${password}@${K8S_DB_HOST}:${K8S_DB_PORT}/ferrobridge?sslmode=verify-full&sslrootcert=/etc/ferrobridge/state-ca/ca.crt" \
    >/dev/null 2>&1 || return 1
  kc create secret generic "$K8S_HL7_OPERATOR_SECRET" --from-literal=password_hash="$hash" >/dev/null 2>&1
}

# FerroPIX as its own release, taking the hospital's patients from FerroBRIDGE
# and giving it their pseudonyms.
k8s_hl7_pix_up() {
  local charts=(deploy/helm/ferroehr/charts/ferropix-*.tgz)
  [[ -f "${charts[0]}" ]] || return 1
  k8s_pix_inputs || return 1
  k8s_pix_issuer_route "$K8S_BRIDGE" || return 1
  K8S_PIX_SOURCE_CLIENT="$K8S_BRIDGE_CLIENT_ID" K8S_PIX_CONSUMER="$K8S_BRIDGE_CLIENT_ID" \
    k8s_pix_values > "$PROBE_TMP/hl7v2-pix-values.yaml"
  k8s_pix_install "${charts[0]}" "$PROBE_TMP/hl7v2-pix-values.yaml"
}

# FerroBRIDGE with its listener open to the pods that carry the sender's label.
k8s_hl7_values() {
  cat > "$PROBE_TMP/bridge-hl7v2-values.yaml" <<YAML
config:
  authz:
    # The administrator who writes FerroBRIDGE's grant below.
    rbac:
      first_admin: ${K8S_BASIC%%:*}
bridge:
  enabled: true
  cdr:
    existingSecret: $K8S_BRIDGE_SECRET
    oauth:
      issuer: $K8S_MACHINES_ISSUER
      tokenEndpoint: http://$K8S_MACHINES:8080/machines/token
      clientId: $K8S_BRIDGE_CLIENT_ID
      scope: system/template-*.cr system/composition-*.crud
      audience: $K8S_MACHINES_AUDIENCE
  state:
    existingSecret: $K8S_HL7_STATE_SECRET
    caConfigMap: $K8S_DB_CA_CONFIGMAP
  hl7v2:
    enabled: true
    ingressFrom:
      - podSelector:
          matchLabels:
            ${K8S_HL7_SENDER_LABEL%=*}: ${K8S_HL7_SENDER_LABEL#*=}
  config:
    auth:
      issuer:
        callers:
          issuer: http://localhost:8180/callers
      basic:
        users:
          - user: $K8S_HL7_OPERATOR
            password_hash_file: /etc/ferrobridge/secrets/operator/password_hash
    basic_grants:
      $K8S_HL7_OPERATOR:
        scopes: [__ferrobridge.operator]
    operations:
      enabled: false
    mappings:
      store_templates: true
    facade:
      enabled: true
      base_url: http://localhost:8080/fhir
      ehr_policy: create_on_first_write
      composition_language: en
      composition_territory: NL
      custodian:
        name: Example hospital
        identifier_system: $K8S_HL7_FACILITY_ISSUER
        identifier_value: $K8S_HL7_FACILITY
    identity_source:
      pseudonym_domain: $K8S_PIX_CLINICAL
      source_domains: [$K8S_PIX_SOURCE_SYSTEM]
      endpoint:
        url: http://$K8S_PIX_RELEASE:8080/fhir
        credentials:
          oauth:
            token_endpoint: http://$K8S_PIX_ISSUER_SVC:8180/machines/token
            client_id: $K8S_BRIDGE_CLIENT_ID
            client_secret_file: /etc/ferrobridge/secrets/cdr/client_secret
            scope: system/Patient.cruds
    inbound:
      enabled: true
    operator:
      enabled: true
  extraVolumes:
    - name: operator
      secret:
        secretName: $K8S_HL7_OPERATOR_SECRET
  extraVolumeMounts:
    - name: operator
      mountPath: /etc/ferrobridge/secrets/operator
      readOnly: true
  networkPolicy:
    ingressFrom:
      - podSelector:
          matchLabels:
            ${K8S_BRIDGE_CLIENT_LABEL%=*}: ${K8S_BRIDGE_CLIENT_LABEL#*=}
    # The machines issuer, FerroPIX with the issuer beside it, and the state
    # store on the host.
    extraEgress:
      - to:
          - podSelector:
              matchLabels:
                app.kubernetes.io/name: $K8S_MACHINES
          - podSelector:
              matchLabels:
                app.kubernetes.io/name: ferropix
        ports:
          - { port: 8080, protocol: TCP }
          - { port: 8180, protocol: TCP }
      - ports:
          - { port: $K8S_DB_PORT, protocol: TCP }
YAML
  k8s_machines_cdr_values > "$PROBE_TMP/machines-cdr-values.yaml"
}

# The development issuer beside FerroBRIDGE, as a sidecar that is ready before
# FerroBRIDGE starts.
k8s_hl7_issuer_sidecar() {
  kc patch deploy "$K8S_BRIDGE" --type strategic --patch "$(cat <<YAML
spec:
  template:
    spec:
      initContainers:
        - name: issuer
          image: $K8S_MACHINES_IMAGE
          restartPolicy: Always
          env:
            - name: SERVER_PORT
              value: "8180"
          startupProbe:
            httpGet: { path: /callers/.well-known/openid-configuration, port: 8180 }
            periodSeconds: 2
            failureThreshold: 60
          securityContext:
            allowPrivilegeEscalation: false
            runAsNonRoot: true
            runAsUser: 65532
            capabilities: { drop: [ALL] }
            seccompProfile: { type: RuntimeDefault }
YAML
)" >/dev/null 2>&1
}

# FerroBRIDGE's rights in the CDR: an AGENT that carries its client id and the
# ROLE it performs, which grants commit_composition as a relay for the one
# facility and the issuer of the clinicians the messages name
# (website/book/src/policy-examples.md, A system client).
k8s_hl7_grant() {
  local party agent="" code
  for party in agent role; do
    jq -n --arg party "$party" --arg agent "$agent" --arg issuer "$K8S_MACHINES_ISSUER" \
      --arg client "$K8S_BRIDGE_CLIENT_ID" --arg facility_issuer "$K8S_HL7_FACILITY_ISSUER" \
      --arg facility "$K8S_HL7_FACILITY" \
      --arg professional_issuer "$K8S_HL7_PROFESSIONAL_ISSUER" '
      def text($v): {_type: "DV_TEXT", value: $v};
      def code($c): {_type: "DV_CODED_TEXT", value: $c, defining_code: {_type: "CODE_PHRASE",
        terminology_id: {_type: "TERMINOLOGY_ID", value: "openehr_access"}, code_string: $c}};
      def element($node; $name; $value):
        {_type: "ELEMENT", archetype_node_id: $node, name: $name, value: $value};
      def tree($node; $name; $items):
        {_type: "ITEM_TREE", archetype_node_id: $node, name: text($name), items: $items};
      def party($type; $archetype; $name): {_type: $type, archetype_node_id: $archetype,
        archetype_details: {_type: "ARCHETYPED", rm_version: "1.1.0",
          archetype_id: {_type: "ARCHETYPE_ID", value: $archetype},
          template_id: {_type: "TEMPLATE_ID", value: ($archetype + ".0.0")}}, name: text($name)};
      def identity($id; $tree; $element): [{_type: "PARTY_IDENTITY", archetype_node_id: $id,
        name: text("Name"), details: tree($tree; "Items"; [element($element; text("Name"); text($client))])}];
      if $party == "agent" then
        party("AGENT"; "openEHR-DEMOGRAPHIC-AGENT.system.v1"; "System agent")
        + {details: tree("id2"; "Identifiers"; [element("id3"; code("client_id");
             {_type: "DV_IDENTIFIER", issuer: $issuer, id: $client, type: "client_id"})]),
           identities: identity("id4"; "id5"; "id6")}
      else
        party("ROLE"; "openEHR-DEMOGRAPHIC-ROLE.system_client.v1"; "System client")
        + {identities: identity("id2"; "id3"; "id4"),
           performer: {_type: "PARTY_REF", namespace: "demographic", type: "AGENT",
             id: {_type: "HIER_OBJECT_ID", value: $agent}},
           capabilities: [{_type: "CAPABILITY", archetype_node_id: "id6", name: text("Relay"),
             credentials: tree("id8"; "Grant"; [
               element("id90"; text("Operation"); code("commit_composition")),
               element("id18"; code("origin"); code("relay")),
               element("id20"; code("professional_identifier_issuer"); text($professional_issuer)),
               {_type: "CLUSTER", archetype_node_id: "id10", name: code("facility"), items: [
                 element("id11"; code("issuer"); text($facility_issuer)),
                 element("id12"; code("identifier"); text($facility))]}])}]}
      end' > "$PROBE_TMP/hl7v2-party.json"
    code="$(curl -s -u "$K8S_BASIC" -X POST -o "$PROBE_TMP/hl7v2-answer" -w "$K8S_HTTP_CODE" \
      -H 'Content-Type: application/json' -H 'Prefer: return=representation' \
      --data-binary "@$PROBE_TMP/hl7v2-party.json" "$K8S_API/demographic/$party")"
    if [[ "$code" != 201 ]]; then
      echo "the $party: $code $(head -c 300 "$PROBE_TMP/hl7v2-answer")"
      return 1
    fi
    [[ -n "$agent" ]] || agent="$(jq -r '.uid.value | split("::")[0]' "$PROBE_TMP/hl7v2-answer")"
  done
}

k8s_hl7_pf_stop() {
  if [[ -n "$K8S_HL7_PF_PID" ]]; then
    disown "$K8S_HL7_PF_PID" 2>/dev/null || true
    kill "$K8S_HL7_PF_PID" >/dev/null 2>&1 || true
    wait "$K8S_HL7_PF_PID" 2>/dev/null || true
  fi
  K8S_HL7_PF_PID=""
}

# Adds the hospital as a sender over the operator API: its two applications,
# the network its pods connect from and the domain its patients are numbered in.
k8s_hl7_sender() {
  local network code
  network="$(kubectl get nodes -o json | jq -c '[.items[].spec.podCIDR | select(. != null)]')"
  kubectl -n "$K8S_NS" port-forward "svc/$K8S_BRIDGE" "${K8S_HL7_FORWARD_PORT}:8080" >/dev/null 2>&1 &
  K8S_HL7_PF_PID=$!
  if ! wait_http "http://127.0.0.1:${K8S_HL7_FORWARD_PORT}/health/readiness" 60 >/dev/null; then
    k8s_hl7_pf_stop
    echo "FerroBRIDGE never answered its readiness with 200"
    return 1
  fi
  code="$(jq -n --argjson network "$network" --arg facility "$K8S_HL7_FACILITY" \
      --arg issuer "$K8S_HL7_FACILITY_ISSUER" --arg domain "$K8S_PIX_SOURCE_SYSTEM" \
      '{name: "example-hospital", kind: "mllp", enabled: true, document: {
        routes: [("ADT", "LAB") | {sending_application: ., sending_facility: $facility, source_cidrs: $network}],
        patient_domains: [$domain], facility_identifier_issuer: $issuer}}' \
    | curl -s -u "$K8S_HL7_OPERATOR:${K8S_BASIC#*:}" -o "$PROBE_TMP/hl7v2-answer" -w "$K8S_HTTP_CODE" \
      -H 'Content-Type: application/json' -H 'Ferrobridge-Reason: the hospital of the probe' \
      --data-binary @- "http://127.0.0.1:${K8S_HL7_FORWARD_PORT}/operator/sources")"
  k8s_hl7_pf_stop
  [[ "$code" == 201 ]] && return 0
  echo "$code $(head -c 300 "$PROBE_TMP/hl7v2-answer")"
  return 1
}

# k8s_hl7_send <message>: what FerroBRIDGE answers to the message, sent over
# MLLP (HL7 v2 Transport Specification: MLLP, Release 1) through the Service
# from a pod that carries the sender's label. A segment ends in a carriage
# return. The connection stays open for the answer.
k8s_hl7_send() {
  local message="$1" name="probe-hl7v2-$$-$RANDOM" phase _i
  # shellcheck disable=SC2016 # the variables belong to the busybox shell, not this one
  kubectl -n "$K8S_NS" run "$name" --image=busybox:1.37 --restart=Never \
    --labels="$K8S_HL7_SENDER_LABEL" --env="MESSAGE=$message" --env="LISTENER=$K8S_HL7" \
    --env="PORT=$K8S_HL7_PORT" --command -- sh -c '
      { printf "\013"; printf "%s\n" "$MESSAGE" | tr "\n" "\r"; printf "\034\r"; sleep 30; } \
        | nc -w 45 "$LISTENER" "$PORT" | tr -d "\013\034" | tr "\r" "\n"' >/dev/null 2>&1
  for _i in $(seq 1 60); do
    phase="$(kc get pod "$name" -o jsonpath="$K8S_PHASE_PATH" 2>/dev/null)"
    case "$phase" in Succeeded | Failed) break ;; *) ;; esac
    sleep 2
  done
  kc logs "$name" 2>/dev/null
  kc delete pod "$name" --ignore-not-found --wait=false >/dev/null 2>&1
}

k8s_hl7_log() { kc logs "deploy/$K8S_BRIDGE" -c bridge --tail=200 2>&1 | grep -E '"level":"(ERROR|WARN)"|rror' | tail -4 | cut -c1-400; }

k8s_hl7_teardown() {
  k8s_hl7_pf_stop
  helm uninstall "$K8S_PIX_RELEASE" -n "$K8S_NS" --wait >/dev/null 2>&1 || true
  kc delete service,networkpolicy "$K8S_PIX_ISSUER_SVC" --ignore-not-found >/dev/null 2>&1
}

probes_k8s_bridge_hl7v2() {
  bold "an HL7 v2 sender in the cluster (bridge.hl7v2.enabled)"

  probe "P-K8S-HL7V2-GUARD" "$PROBE_BROKEN" "chart" "#8475" \
    "bridge.hl7v2.enabled with no sender's network named is refused at render"
  k8s_hl7_values
  assert_contains "$(helm template "$K8S_RELEASE" deploy/helm/ferroehr -n "$K8S_NS" \
      -f "$K8S_AUTH_VALUES" --set database.existingSecret=ferroehr-db --set terminology.enabled=true \
      -f "$PROBE_TMP/machines-cdr-values.yaml" -f "$PROBE_TMP/bridge-hl7v2-values.yaml" \
      --set bridge.hl7v2.ingressFrom=null 2>&1)" "bridge.hl7v2.ingressFrom" \
    "a listener nobody may reach is a mistake the render has to name"
  probe_done

  if ! k8s_hl7_inputs || ! k8s_hl7_pix_up; then
    uncovered "an HL7 v2 message through the chart (P-K8S-HL7V2-BOOT and after)" \
      "FerroBRIDGE's state database, its Secrets or the FerroPIX release beside it could not be set up"
    k8s_hl7_teardown
    return 0
  fi

  probe "P-K8S-HL7V2-BOOT" "$PROBE_WORKING" "chart" "#8475" \
    "FerroBRIDGE runs with its HL7 v2 listener, its grant in the CDR and one sender"
  local seen=""
  k8s_pf_stop
  if ! k8s_install --set terminology.enabled=true -f "$PROBE_TMP/machines-cdr-values.yaml" \
       -f "$PROBE_TMP/bridge-hl7v2-values.yaml"; then
    probe_fail "the chart installed with the listener on" "$K8S_HELM_REFUSED"
  elif ! k8s_hl7_issuer_sidecar || ! k8s_rollout 240s || ! k8s_pf_start; then
    probe_fail "the CDR serving beside FerroBRIDGE" "no rollout, no forward, or the issuer was not patched in"
  elif ! seen="$(k8s_hl7_grant)"; then
    probe_fail "FerroBRIDGE's AGENT and ROLE stored (201)" "$seen"
  elif ! k8s_bridge_rollout 420s; then
    probe_fail "a rolled-out FerroBRIDGE" "$(k8s_hl7_log)"
  elif ! seen="$(k8s_hl7_sender)"; then
    probe_fail "the sender added at POST /operator/sources (201)" "$seen" "$(k8s_hl7_log)"
  fi
  local ready=1
  [[ "$PROBE_FAILED" -eq 0 ]] || ready=0
  probe_done
  if [[ "$ready" -eq 0 ]]; then
    uncovered "the HL7 v2 rows after P-K8S-HL7V2-BOOT" "FerroBRIDGE or its sender never came up"
    k8s_hl7_teardown
    return 0
  fi

  probe "P-K8S-HL7V2-NETPOL" "$PROBE_WORKING" "chart" "#8475" \
    "the HL7 v2 port refuses a pod that is not among bridge.hl7v2.ingressFrom"
  local ip
  ip="$(kc get service "$K8S_HL7" -o jsonpath='{.spec.clusterIP}' 2>/dev/null)"
  assert_eq "1" "$(k8s_term_nc "$K8S_NS" "$ip" "$K8S_HL7_PORT")" \
    "the row below shows that a named sender gets through, so a refusal here is the policy's"
  probe_done

  probe "P-K8S-HL7V2-RESULT" "$PROBE_WORKING" "chart" "#8475" \
    "a registration and one ORU^R01 sent through the Service are stored, and AQL finds the result"
  assert_contains "$(k8s_hl7_send "$K8S_HL7_ADT")" "MSA|AA|PROBE-ADT-1" \
    "the registration of the invented patient; $(k8s_hl7_log)"
  assert_contains "$(k8s_hl7_send "$K8S_HL7_ORU")" "MSA|AA|PROBE-LAB-1" \
    "AA says that the CDR has committed the result; $(k8s_hl7_log)"
  local query="SELECT r/items[at0024]/value/value AS test, r/items[at0001]/value/magnitude AS value, r/items[at0001]/value/units AS unit FROM EHR e CONTAINS CLUSTER r[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]"
  seen="$(jq -n --arg q "$query" '{q: $q}' | curl -s -u "$K8S_BASIC" \
    -H 'Content-Type: application/json' --data-binary @- "$K8S_API/query/aql")"
  assert_eq '[["Glucose",5.4,"mmol/L"]]' "$(jq -c '.rows' <<<"$seen" 2>/dev/null)" \
    "the one result of the message, read from the record; the answer was $(head -c 300 <<<"$seen")"
  probe_done

  uncovered "the HL7 v2 listener over TLS, and its Service as a LoadBalancer or NodePort" \
    "the probe's sender is a pod that speaks plain MLLP; deploy/helm/validate.sh holds the render of both"
  k8s_hl7_teardown
}

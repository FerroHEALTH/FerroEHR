#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The Caddy overlay's probe family (#8108): the quickstart behind the proxy the
# release ships, on localhost with Caddy's own CA. A user signs in to the viewer
# over HTTPS, no plain port is open, and the proxy's log names no address.
#
# Sourced by scripts/deploy-probe.sh; never run directly.

caddy_files=(-f docker-compose.yml -f docker-compose.caddy.yml)
CADDY_LAYER="compose"
CADDY_URL="https://localhost"

caddy_up() {
  FERROEHR_VIEWER_APP_KEY="$(openssl rand -base64 32)"
  export FERROEHR_VIEWER_APP_KEY
  # The issuer's container owns the network namespace, so the stack starts anew
  # over the kept volumes.
  dc -f docker-compose.yml --profile s3 down --remove-orphans >/dev/null 2>&1
  dc "${caddy_files[@]}" up -d --wait caddy ferroehr-viewer ferroehr-provision > "$PROBE_TMP/caddy-up.log" 2>&1 \
    || red "the Caddy overlay did not come up: $(tail -5 "$PROBE_TMP/caddy-up.log" | tr '\n' ' ')"
  dc "${caddy_files[@]}" cp caddy:/data/caddy/pki/authorities/local/root.crt \
    "$PROBE_TMP/caddy-root.crt" >/dev/null 2>&1
}

# curl over Caddy's own CA, with the browser's cookies in one jar.
caddy_curl() {
  curl -sS --cacert "$PROBE_TMP/caddy-root.crt" -b "$PROBE_TMP/caddy.jar" -c "$PROBE_TMP/caddy.jar" "$@"
}

# The jq filter $1 over the Inertia page a body holds: a page with no content
# answers 200 too, so the status alone does not say that it was drawn.
page_data() {
  sed -nE 's#.*<script data-page="app" type="application/json">(.*)</script><div.*#\1#p' | jq -r "$1"
}

# Where a form with a wrong password lands and what the page there says, for a
# browser that names the form's page with the curl arguments given. A redirect
# to http is not followed, and curl then answers with an error.
caddy_refused() {
  local at
  at="$(caddy_curl -L --proto-redir '=https' -o "$PROBE_TMP/caddy-refused.html" -w '%{url_effective}' "$@" \
    -d "_token=$token" -d username=ferroehr -d password=wrong "$CADDY_URL/sign-in")" || at="no page over https"
  echo "$at $(page_data '"\(.component) \(.props.errors.account)"' < "$PROBE_TMP/caddy-refused.html")"
}

probes_caddy() {
  bold "the Caddy overlay"
  caddy_up

  probe "P-CADDY-HTTPS" "$PROBE_WORKING" "$CADDY_LAYER" "#8108" \
    "the viewer and the API answer over HTTPS on one host name"
  local viewer api
  viewer="$(caddy_curl "$CADDY_URL/sign-in" | page_data .component)"
  api="$(caddy_curl -o /dev/null -w '%{http_code}' "$CADDY_URL/ferroehr/rest/status")"
  assert_eq "Auth/SignIn 200" "$viewer $api" "Caddy ends TLS and routes /ferroehr/* to the CDR"
  probe_done

  probe "P-CADDY-REDIRECT" "$PROBE_WORKING" "$CADDY_LAYER" "#8108" "plain http is sent on to https"
  assert_eq "$CADDY_URL/sign-in" \
    "$(curl -sS -o /dev/null -w '%{redirect_url}' http://localhost/sign-in)" \
    "a browser that types the name lands on https"
  probe_done

  # A refused form goes back to its own page over https, because the viewer
  # believes the proxy's X-Forwarded-Proto. A browser names that page in
  # Console-Page, since the viewer answers Referrer-Policy: no-referrer; a full
  # Referer is the case that went back over http.
  probe "P-CADDY-REFUSED" "$PROBE_WORKING" "$CADDY_LAYER" "#8108" \
    "a refused form lands on its own page over HTTPS with its message"
  local token landed="$CADDY_URL/sign-in Auth/SignIn account"
  token="$(caddy_curl "$CADDY_URL/sign-in" | sed -nE 's/.*name="csrf-token" content="([^"]*)".*/\1/p')"
  assert_eq "$landed, $landed" \
    "$(caddy_refused -e "$CADDY_URL/sign-in"), $(caddy_refused -H 'Console-Page: /sign-in')" \
    "named by Referer and by Console-Page alike"
  probe_done

  probe "P-CADDY-SIGN-IN" "$PROBE_WORKING" "$CADDY_LAYER" "#8108" \
    "a user signs in to the viewer over HTTPS and reads a page"
  caddy_curl -o /dev/null -e "$CADDY_URL/sign-in" \
    -d "_token=$token" -d username=ferroehr -d password=ferroehr "$CADDY_URL/sign-in"
  assert_eq "Patients" "$(caddy_curl "$CADDY_URL/patients" | page_data .component)" \
    "the account opens the patient list"
  probe_done

  probe "P-CADDY-CLOSED" "$PROBE_WORKING" "$CADDY_LAYER" "#8108" \
    "no port but Caddy's is published"
  local port status open=""
  for port in 8080 3000 8090 8180; do
    status=0
    curl -s -o /dev/null --max-time 5 "http://localhost:$port/" || status=$?
    # NOTE: curl's manual, EXIT CODES: 7, "Failed to connect to host".
    [[ "$status" -eq 7 ]] || open="$open $port"
  done
  assert_eq "" "$open" "the viewer and the CDR are reached through the proxy alone"
  probe_done

  probe "P-CADDY-USER" "$PROBE_WORKING" "$CADDY_LAYER" "#8108" \
    "Caddy runs as an ordinary user"
  assert_eq "65532" "$(dc "${caddy_files[@]}" exec -T caddy id -u 2>/dev/null)" \
    "it opens ports 80 and 443 without a capability"
  probe_done

  probe "P-CADDY-LOG" "$PROBE_WORKING" "$CADDY_LAYER" "#8108" \
    "the proxy's log names no address of a request"
  dc "${caddy_files[@]}" stop -t 30 ferroehr-viewer >/dev/null 2>&1
  caddy_curl -o /dev/null "$CADDY_URL/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821"
  dc "${caddy_files[@]}" logs --no-color --no-log-prefix caddy > "$PROBE_TMP/caddy.log" 2>&1
  if [[ ! -s "$PROBE_TMP/caddy.log" ]]; then
    probe_fail "Caddy's own log" "an empty log" "the probe has to read the log it judges"
  else
    assert_eq "0" "$(grep -cE '7d2f9a1c|"uri"' "$PROBE_TMP/caddy.log")" \
      "a page's address can name a record, also on the line of a failed request"
  fi
  probe_done
}

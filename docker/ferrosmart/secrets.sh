#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Makes the secret files of the FerroSMART overlays (docker-compose.ferrosmart.yml
# and an upstream overlay beside it) into DIR, default ./secrets/ferrosmart. A
# file that exists is kept, except the viewer's client document, which holds no
# secret and is written again with the scopes of this release, and a client
# document of the console whose key is cut short, which is written again from the
# key it belongs to.
#
#   postgres_password        FerroSMART's own PostgreSQL
#   database_url             the URL FerroSMART reaches it by
#   signing_key.pem          the RS256 key FerroSMART signs every access token with
#   upstream_assertion_key.pem
#                            the key FerroSMART authenticates to Keycloak with
#                            (private_key_jwt, OpenID Connect Core 1.0 §9)
#   backend_key.pem          the P-384 key of FerroSMART's own Backend Services
#                            client (ES384)
#   console_key.pem          the P-256 key FerroSMART's console signs its client
#                            assertions with (RFC 7523 §2.2)
#   console_client.json      the console's client document with the public half
#                            of that key
#   console.env              APP_KEY, the key the console seals its cookies with
#   viewer_key.pem           the viewer's client key at FerroSMART, ML-DSA-65
#                            (RFC 9964 §5, in the PKCS#8 form of RFC 9881 §6)
#   viewer_client.json       the viewer's client document with the public half
#                            of that key, which `ferrosmart client apply` registers
#
# FerroSMART runs as uid 65532 and the viewer as another non-root user, so
# the files are readable by every user: a local example, never a deployment.
# Needs openssl and jq. The ML-DSA key needs OpenSSL 3.5 or later; with
# an older one, openssl runs from the pinned PostgreSQL image of the overlay,
# so docker is needed too. No specification governs this script: our own
# design.
#
#   secrets.sh [DIR]        make the files
#   secrets.sh --self-test  prove that a pipe written in pieces cuts no key
set -euo pipefail

b64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }

# Prints x and y of the P-256 key whose SubjectPublicKeyInfo stdin holds as DER:
# the last 64 octets, 32 for each (RFC 7518 §6.2.1). Fails when it holds fewer.
# Both are cut from a file: a program may write a pipe in pieces, and a reader
# that takes one of them gets a short x (#8293).
coordinates_of() {
  local point size x y
  point="$(mktemp)"
  tail -c 64 > "$point"
  size="$(wc -c < "$point")"
  x="$(head -c 32 "$point" | b64url)"
  y="$(tail -c 32 "$point" | b64url)"
  unlink "$point"
  ((size == 64)) || return 1
  printf '%s %s\n' "$x" "$y"
}

# Reads one invented key while every `tail` hands its output over in two pieces,
# parted at each octet in turn, as the Rust coreutils do at a newline octet.
self_test() {
  local spki want got at
  spki="$(mktemp)"
  openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 2> /dev/null |
    openssl pkey -pubout -outform DER > "$spki"
  want="$(coordinates_of < "$spki")"
  tail() {
    local whole
    whole="$(mktemp)"
    command tail "$@" > "$whole"
    command head -c "$at" "$whole"
    sleep 0.01
    command tail -c "+$((at + 1))" "$whole"
    unlink "$whole"
  }
  for at in {1..63}; do
    got="$(coordinates_of < "$spki")" || got=refused
    if [[ "$got" != "$want" ]]; then
      echo "secrets.sh: self-test: a key parted after octet $at is read as another" >&2
      return 1
    fi
  done
  unset -f tail
  if tail -c 63 "$spki" | coordinates_of > /dev/null; then
    echo "secrets.sh: self-test: a key that is cut short is not refused" >&2
    return 1
  fi
  unlink "$spki"
  echo "secrets.sh: self-test OK (a key parted at each of 63 octets is read whole, a short one is refused)."
}

if [[ "${1-}" == --self-test ]]; then
  self_test
  exit
fi

dir="${1:-./secrets/ferrosmart}"
mkdir -p "$dir"

keep() { [[ -s "$dir/$1" ]]; }

# Whether the console's client document holds a whole key, 43 characters for each
# coordinate: an earlier version of this script could write a short x (#8293).
keep_console_client() {
  keep console_client.json &&
    jq -e '.jwks.keys[0] | (.x | length) == 43 and (.y | length) == 43' "$dir/console_client.json" > /dev/null
}

# The overlay's PostgreSQL image (docker-compose.ferrosmart.yml), a Debian
# trixie image whose OpenSSL makes ML-DSA keys.
OPENSSL_IMAGE="postgres:19.0@sha256:f8f9045d6c44914ba11f543c384de341695e210d2af440c6b82a409de20a80c6"

# Runs openssl with ML-DSA: the local one when it has ML-DSA-65, else the
# image's, reading stdin and writing stdout.
openssl_ml_dsa() {
  local listed
  listed="$(openssl list -signature-algorithms 2> /dev/null || true)"
  if grep -q 'ML-DSA-65' <<< "$listed"; then
    openssl "$@"
  else
    docker run --rm -i --entrypoint openssl "$OPENSSL_IMAGE" "$@"
  fi
}

keep postgres_password || openssl rand -hex 24 | tr -d '\n' > "$dir/postgres_password"
keep database_url || printf 'postgresql://ferrosmart:%s@ferrosmart-postgres:5432/ferrosmart?sslmode=verify-full&sslrootcert=/etc/ferrosmart-db-ca/ca.crt' \
  "$(cat "$dir/postgres_password")" > "$dir/database_url"
for key in signing_key upstream_assertion_key; do
  keep "$key.pem" || openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 \
    -out "$dir/$key.pem" 2> /dev/null
done
keep backend_key.pem || openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 \
  -out "$dir/backend_key.pem" 2> /dev/null
keep console_key.pem || openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 \
  -out "$dir/console_key.pem" 2> /dev/null
keep console.env || printf 'APP_KEY=base64:%s\n' "$(openssl rand -base64 32)" > "$dir/console.env"
if ! keep_console_client; then
  if ! coordinates="$(openssl pkey -in "$dir/console_key.pem" -pubout -outform DER | coordinates_of)"; then
    echo "secrets.sh: the console's public key could not be read from $dir/console_key.pem" >&2
    exit 1
  fi
  jq -n --arg x "${coordinates% *}" --arg y "${coordinates#* }" '{
    client_id: "ferrosmart-console",
    client_name: "FerroSMART console",
    token_endpoint_auth_method: "private_key_jwt",
    jwks: {keys: [{kty: "EC", crv: "P-256", kid: "console", alg: "ES256", use: "sig", x: $x, y: $y}]},
    scope: "system/interaction",
    grant_types: ["client_credentials"]
  }' > "$dir/console_client.json"
fi
if ! keep viewer_key.pem; then
  openssl_ml_dsa genpkey -algorithm ML-DSA-65 > "$dir/viewer_key.pem"
fi
# RFC 9881 §4: the public key is the last 1952 octets of the ML-DSA-65
# SubjectPublicKeyInfo, the `pub` of an AKP key (RFC 9964 §3).
public="$(openssl_ml_dsa pkey -pubout -outform DER < "$dir/viewer_key.pem" | tail -c 1952 |
  openssl base64 -A | tr '+/' '-_' | tr -d '=')"
jq -n --arg pub "$public" '{
  client_id: "ferroehr-viewer",
  client_name: "FerroEHR Viewer",
  token_endpoint_auth_method: "private_key_jwt",
  jwks: {keys: [{kty: "AKP", kid: "ferroehr-viewer", alg: "ML-DSA-65", use: "sig", pub: $pub}]},
  redirect_uris: ["http://localhost:3000/auth/callback"],
  scope: "openid user/composition-*.cruds user/aql-*.cruds user/template-*.cruds __ferroehr.platform system/launch.c",
  grant_types: ["authorization_code"],
  resources: ["http://localhost:8080/ferroehr/rest/openehr/v1"]
}' > "$dir/viewer_client.json"
# Only the files: a directory a caller keeps beside them must stay traversable.
find "$dir" -maxdepth 1 -type f -exec chmod 0644 {} +
echo "the FerroSMART secrets are in $dir"

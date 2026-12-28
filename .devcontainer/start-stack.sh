#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# Codespace start-time boot (#2709): bring the published quickstart stack up
# and wait until the server reports healthy, then print where everything is.
# Runs on every container start (postStartCommand), so a resumed Codespace
# comes back serving without any manual step.
set -Eeuo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# The viewer seals its cookies with this key and does not start without one; a
# new key at a restart only ends the sessions of the one before.
export FERROEHR_VIEWER_APP_KEY="${FERROEHR_VIEWER_APP_KEY:-$(openssl rand -base64 32)}"

docker compose -f docker-compose.yml --profile viewer up -d --wait

cat <<'EOF'

FerroEHR is up.

  API + Swagger UI   http://localhost:8080/ferroehr/rest/swagger-ui
  Health             http://localhost:8080/health
  Viewer             http://localhost:3000
  Credentials        ferroehr / ferroehr

In a Codespace, open the forwarded ports 8080 and 3000 from the PORTS panel.
A two-minute walkthrough (create an EHR, upload a template, commit a
composition, query it back) is in the docs: https://ferroehr.eu/docs/latest/getting-started.html
EOF

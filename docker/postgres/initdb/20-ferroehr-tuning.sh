#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Server settings FerroEHR's workload needs, written once with ALTER SYSTEM on
# an empty data directory, so they hold under any command line that does not
# set them itself. No openEHR spec governs them: our own tuning.
set -Eeuo pipefail

# NOTE: PostgreSQL 19, Automatic Vacuuming; a 15 s wake spreads the audit hold tables' vacuum evenly (#6879).
psql -v ON_ERROR_STOP=1 --username "$POSTGRES_USER" --dbname "$POSTGRES_DB" \
  -c "ALTER SYSTEM SET autovacuum_naptime = '15s'"

echo "ferroehr init: autovacuum_naptime set to 15s"

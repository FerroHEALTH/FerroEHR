#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Fail when the configuration reference drifted from the configuration types
# (#5316).
#
# tools/config-reference generates the shipped default ferroehr.toml
# (app/ferroehr/assets/ferroehr.default.toml) from the JSON Schema of
# `ferroehr::config::FerroEhrConfig`: every key with its default under its
# description. The book's reference page includes that file whole. Its
# `--check` writes nothing and fails when the committed file differs from what
# the types generate, and both modes fail on a key the schema leaves without a
# class (`x-ferroehr-class`: infrastructure, trust, or optional with a
# default) or on a class entry that names no key (#5455). No specification
# governs the reference: our own design.
#
# A refusal prints the difference, committed lines as `-` and generated ones as
# `+`, so the log alone says what to change.
#
# Usage: scripts/checks/config-reference.sh
set -euo pipefail

# shellcheck source=scripts/lib/guard-args.sh
. "$(dirname "$0")/../lib/guard-args.sh"

[[ "$#" -eq 0 ]] || guard_usage ""
cd "$(dirname "$0")/../.."
reference="app/ferroehr/assets/ferroehr.default.toml"
if ! cargo run -q --locked -p config-reference -- --check; then
  # diff answers 1 for the difference it prints; the refusal stands either way.
  cargo run -q --locked -p config-reference -- --print \
    | diff -u --label "$reference (committed)" --label "$reference (generated)" "$reference" - >&2 || true
  exit 1
fi
echo "config-reference: the reference matches the configuration types"

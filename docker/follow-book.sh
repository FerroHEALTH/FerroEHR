#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# What the tests that follow the book share (no specification governs this:
# our own design). Sourced by docker/smoke-test.sh and docker/restore-test.sh,
# never run by itself.
#
# A test runs the commands README.md and the book show, read from those pages:
# each fenced block under a `<!-- smoke:<name> -->` line, with
# `follow "$PAGE" <name>`. The one thing that differs from a reader's machine
# is where a download comes from: `curl` serves the addresses of a FerroEHR
# release from the files scripts/release/quickstart-files.sh stages, which are
# the files the release attaches, and fails for a file that is not among them.
#
# The caller sets ROOT_DIR, ATTACHED (the directory of the staged files) and
# ANSWER (the file the last answer is written to).

readonly RELEASE_URL="https://github.com/FerroHEALTH/FerroEHR/releases/latest/download/"

# What the test runs now, and whether it ended with a reason of its own.
STEP="the start"
SAID=""

# Ends the test with the reason `$1`, on the one line an annotation shows.
fail() {
  SAID=1
  echo "::error::$1"
  exit 1
}

# says TEXT WHAT: the last answer holds TEXT, or the test ends with WHAT, after
# both are printed.
says() {
  local text="$1" what="$2"
  if grep -qF -- "$text" "$ANSWER"; then return 0; fi
  echo "expected: $text"
  echo "got:"
  cat "$ANSWER"
  fail "$what"
}

# stopped STATUS: names the step and the last answer of a test that ended by a
# command of its own. The EXIT trap of each test calls it first.
stopped() {
  local status="$1"
  if [[ "$status" -eq 0 || -n "$SAID" ]]; then return 0; fi
  if [[ -s "${ANSWER:-}" ]]; then
    echo "the last answer:"
    head -c 4000 "$ANSWER"
    echo
  fi
  echo "::error::a command failed with exit code $status in: $STEP"
}

# The commands of the pages call this in place of curl.
curl() {
  local arg
  local -a args=()
  for arg in "$@"; do
    args+=("${arg/#"$RELEASE_URL"/"file://$ATTACHED/"}")
  done
  command curl "${args[@]}"
}

# follow PAGE NAME: runs the block NAME of PAGE as it stands, in this shell, so
# a variable one block sets is there for the next.
follow() {
  local page="$1" name="$2" commands
  commands="$(bash "$ROOT_DIR/scripts/checks/readme-quickstart.sh" --block "$ROOT_DIR/$page" "$name")"
  STEP="$page: $name"
  echo "==> $STEP"
  printf '%s\n' "$commands"
  eval "$commands" > "$ANSWER"
  head -c 2000 "$ANSWER"
  echo
}

# expect FILTER WHAT: the last answer is JSON for which FILTER holds.
expect() {
  if jq -e "$1" "$ANSWER" > /dev/null; then return 0; fi
  echo "expected: $1"
  echo "got:"
  head -c 4000 "$ANSWER"
  echo
  fail "$2"
}

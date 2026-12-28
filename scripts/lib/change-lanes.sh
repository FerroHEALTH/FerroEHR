#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Which CI lanes a change needs: the path classifiers of the `changes` jobs in
# ci.yml and docs.yml, in one place (#4208). ci.yml reads the
# conformance lane too, for the catalogue it runs on a pull request (#4539).
#
# It reads the changed-path list on stdin, whole, and prints one `lane=true`
# or `lane=false` line per lane of the named workflow, the form
# $GITHUB_OUTPUT takes. Every match runs against a here-string: a list past
# the 64 KiB pipe buffer piped into `grep -q` under pipefail dies of
# SIGPIPE at an early match and reads the match as a miss.
#
# An empty list answers false for every lane. The caller keeps its own
# fallback, every lane true, for a base it cannot diff against.
#
# Usage:
#   scripts/lib/change-lanes.sh <ci|docs|conformance> < paths
#   scripts/lib/change-lanes.sh --self-test
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
readonly ROOT

# The lanes, one per line: workflow|lane|extended regex over one path.
# Each lane's reason, with the issue that set it:
#
# ci deploy: the deployment harness, the compose files and the server image. The
# hosted sandbox's files and the guard that reads them (#5396), and the
# sandbox's seed, which the deploy-probe job runs (#8553).
# ci quickstart (#8341, #8340, #8373): what docker/smoke-test.sh,
# docker/restore-test.sh and docker/production-test.sh follow and nothing else: the files a release attaches
# with what they are made of, the pages whose commands they run, the scripts
# that read and stage them, and the migrations a restore has to bring back.
# ci code: the Rust trees and manifests and the shared corpus (#2811), for the
# whole-tree lanes (rustfmt, cargo-deny, cargo-machete); a script costs no
# Rust run. The sandbox viewer posture is read by a viewer test (#4985).
# ci codegen (#7929): the scripts the drift lane runs, beside the server
# packages affected.sh reaches.
# ci viewer (#5396, #7761): what shipped-viewer-configs reads beside the
# deploy and helm lanes: the viewer, the lockfile, the guard and the recipe.
# ci viewer_sign_in (#8140): the viewer's own sign-in and app launch, its
# configuration and its manifest. A change of the viewer runs the hospital
# scenario behind one sign-in provider, and behind both when it touches these.
# The session crate's pin stands in the root manifest and the lockfile, which
# reach every package, so it runs both as well.
# ci server_dockerfile: the Dockerfile and the build-context ignore list.
# ci viewer_dockerfile (#4222): the viewer Dockerfile and the same ignore list.
# ci helm (#2110): the chart and the recipe. ci chart_boot (#2159) is a
# superset: the overlays and the configuration they are written against.
# ci perf (#5081): the server build (never the viewer), the server and
# database images and the perf gate's inputs; on a push it decides whether
# main writes the server binary cache (the gate itself runs in nightly.yml).
# ci workflows (#2373): the recipe of the cargo lanes.
# ci vex (#2370): the OpenVEX documents and the checks the deny job runs.
# ci cache (#4546): what the rust-cache key hashes, every manifest, the
# lockfile, the toolchain, the cargo configuration, and the recipe's env, so a
# push that moves one writes main's cargo caches again.
# ci instructions (#6519): the callgrind ceilings and their script, which no
# Rust source names.
# ci semver (#5353): what the published openehr-* crates package or the SemVer
# judge reads: the crates, the manifests the members inherit from, the lock,
# the toolchain, the judge, its pin and the recipe.
# ci fuzz (#4740): the harness build. Its row is not in the table: fuzz_lane
# derives it from the path-dependency closure of fuzz/Cargo.toml on every run,
# so a crate the harnesses come to depend on is covered the day it is added.
# docs: the site sources and every input of the build's own gates.
# conformance (#4449): the server build (never the viewer), the party set,
# the committed record its run is compared with (#6747), the conformance
# deployment's compose files and what it mounts, the pipeline scripts and
# the recipe, conformance.yml, which ci.yml calls.
readonly LANES='ci|deploy|^(scripts/deploy-probe|scripts/sandbox/|docker-compose|docker/|deploy/hosted/|scripts/checks/shipped-configs\.sh$)
ci|quickstart|^(docker-compose(\.(caddy|db-publish|ferrosmart(-keycloak)?|keycloak|observability|production|terminology))?\.yml$|ferroehr\.production\.toml$|Caddyfile$|README\.md$|website/book/src/(getting-started|database-operations|installation/compose-(overlays|production))\.md$|app/ferroehr/migrations/|docker/((smoke-test|restore-test|production-test|follow-book)\.sh$|postgres/|terminology/seed/|ferrosmart/)|scripts/checks/readme-quickstart\.sh$|scripts/release/quickstart-(compose|files)\.sh$|deploy/quickstart/|corpus/templates/(ckm/vital-signs|dt_coded_text_binding_sct)\.opt$|corpus/fixtures/composition/terminology_binding_sct_(non_)?member\.json$)
ci|code|^deploy/hosted/ferroehr-viewer\.sandbox\.toml$|^(app/|crates/|tools/|corpus/|\.cargo/|\.config/|Cargo\.toml$|Cargo\.lock$|rust-toolchain\.toml$|rustfmt\.toml$|clippy\.toml$|deny\.toml$)
ci|viewer|^(app/ferroehr-viewer/|Cargo\.lock$|scripts/checks/shipped-configs\.sh$|\.github/workflows/ci\.yml$)
ci|viewer_sign_in|^app/ferroehr-viewer/(Cargo\.toml$|src/(sign_in|launch|viewer)\.rs$|src/config/|src/http/handlers/(auth|launch)\.rs$|src/http/middleware/signed_in\.rs$|resources/js/pages/Auth/)
ci|codegen|^scripts/(checks/(codegen-drift|config-reference)|vendor/codegen-inputs)\.sh$
ci|server_dockerfile|^(docker/Dockerfile|\.dockerignore)$
ci|viewer_dockerfile|^(docker/viewer/Dockerfile|\.dockerignore)$
ci|helm|^(deploy/helm/|\.github/workflows/ci\.yml$)
ci|chart_boot|^(deploy/helm/|\.github/workflows/ci\.yml$|docker/Dockerfile$|app/ferroehr/src/config/|app/ferroehr/assets/ferroehr\.default\.toml$|app/ferroehr-rest/src/config\.rs$|app/ferroehr/src/report\.rs$)
ci|perf|^(app/ferroehr(-rest|-server|-ext)?/|crates/|\.cargo/|Cargo\.toml$|Cargo\.lock$|rust-toolchain\.toml$|\.dockerignore$|docker/Dockerfile$|docker/postgres/|perf/|scripts/perf/(gate|access-seed|replicas)\.sh$|scripts/scim-provision\.sh$|docs/VERSIONS\.md$|\.github/workflows/ci\.yml$)
ci|workflows|^\.github/workflows/ci\.yml$
ci|vex|^(security/vex/|scripts/checks/(vex-reachability|advisory-exceptions|vex-linkage)\.sh$)
ci|cache|(^|/)Cargo\.(toml|lock)$|^rust-toolchain\.toml$|^\.cargo/config\.toml$|^\.github/workflows/ci\.yml$
ci|instructions|^(perf/instructions\.ceilings|scripts/perf/instructions\.sh)$
ci|semver|^(crates/|Cargo\.toml$|Cargo\.lock$|rust-toolchain\.toml$|docs/VERSIONS\.md$|scripts/checks/semver\.sh$|scripts/lib/public-deps\.sh$|\.github/workflows/ci\.yml$)
docs|docs|^(website/|docs/conformance/|docs/benchmarks/|scripts/(render|site)/|scripts/lib/veredictum\.sh$|scripts/checks/(docs-claims|conformance-numbers)\.sh$|\.github/workflows/docs(-build)?\.yml$|\.github/actions/docs-toolchain/)
conformance|conformance|^(app/ferroehr(-rest|-server|-ext)?/|crates/|tools/|\.cargo/|Cargo\.toml$|Cargo\.lock$|rust-toolchain\.toml$|\.dockerignore$|docker/Dockerfile$|docker/sut-[^/]+\.yml$|docker/ferroehr\.dev\.toml$|docker/postgres/|docker/terminology/|docs/conformance/party/|docs/conformance/ferroehr/results\.json$|scripts/conformance(-record|-deviations)?\.sh$|scripts/lib/(veredictum|cnf-compose)\.sh$|\.github/workflows/conformance\.yml$)'

# path_dependencies <manifest>: the `path =` value of every normal and build
# dependency the manifest declares, in the inline and in the table form, one
# per line. A dev-dependency is never compiled into a dependant, so it is
# left out.
path_dependencies() {
  local manifest="$1"
  awk '
    /^[ \t]*\[/ {
      section = $0
      gsub(/[ \t]/, "", section)
      deps = (section ~ /^\[(.*\.)?(build-)?dependencies(\.[^]]+)?\]$/)
      next
    }
    deps && match($0, /path[ \t]*=[ \t]*"[^"]+"/) {
      value = substr($0, RSTART, RLENGTH)
      sub(/^path[ \t]*=[ \t]*"/, "", value)
      sub(/"$/, "", value)
      print value
    }
  ' "$manifest"
}

# fuzz_crates <root>: the directory, relative to <root>, of every crate the
# fuzz harnesses build, the path-dependency closure of fuzz/Cargo.toml, sorted.
fuzz_crates() {
  local root="$1" queue=("fuzz") seen=$'\n' dir dep target
  while [[ "${#queue[@]}" -gt 0 ]]; do
    dir="${queue[0]}"
    queue=("${queue[@]:1}")
    [[ -f "$root/$dir/Cargo.toml" ]] || {
      echo "change-lanes: $dir/Cargo.toml, which the fuzz harnesses reach, does not exist" >&2
      return 1
    }
    while IFS= read -r dep; do
      [[ -n "$dep" ]] || continue
      target=$(cd "$root/$dir/$dep" 2>/dev/null && pwd -P) || {
        echo "change-lanes: $dir/Cargo.toml names the path dependency $dep, which does not exist" >&2
        return 1
      }
      target="${target#"$(cd "$root" && pwd -P)"/}"
      [[ "$seen" == *$'\n'"$target"$'\n'* ]] && continue
      seen+="$target"$'\n'
      queue+=("$target")
    done < <(path_dependencies "$root/$dir/Cargo.toml")
  done
  sed '/^$/d' <<<"$seen" | sort
}

# fuzz_lane <root>: the `ci|fuzz|regex` row: the harnesses, every crate they
# build, the root manifest those crates inherit their workspace keys from,
# and the two recipes the harness build runs in (#4740).
fuzz_lane() {
  local crates
  crates=$(fuzz_crates "$1") || return 1
  printf 'ci|fuzz|^(fuzz/|%s|Cargo\\.toml$|\\.github/workflows/(ci|fuzz)\\.yml$)\n' \
    "$(sed -e 's/[.]/\\./g' -e 's|$|/|' <<<"$crates" | paste -sd'|' -)"
}


# classify <workflow> <paths>: print `lane=true|false` for each of its lanes.
classify() {
  local workflow="$1" paths="$2" set lane regex found=0 lanes="$LANES" fuzz
  if [[ "$workflow" == ci ]]; then
    fuzz=$(fuzz_lane "$ROOT") || return 1
    lanes+=$'\n'"$fuzz"
  fi
  while IFS='|' read -r set lane regex; do
    [[ "$set" == "$workflow" ]] || continue
    found=1
    if [[ -n "$paths" ]] && grep -qE -- "$regex" <<<"$paths"; then
      printf '%s=true\n' "$lane"
    else
      printf '%s=false\n' "$lane"
    fi
  done <<<"$lanes"
  [[ "$found" -eq 1 ]] || { echo "change-lanes: unknown workflow '$workflow' (ci, docs or conformance)" >&2; return 2; }
}

# filler <n>: n long paths no lane matches, so the list tops the pipe buffer.
filler() {
  local count="$1" i
  for ((i = 1; i <= count; i++)); do
    printf 'zz-filler/a/directory/deep/enough/that/two/thousand/paths/top/the/pipe/buffer/file-%04d.txt\n' "$i"
  done
}

self_test() {
  local failures=0 cases=0 big name workflow first last want got
  big=$(filler 1999)
  if [[ "${#big}" -le 65536 ]]; then
    echo "self-test: the filler is ${#big} bytes, not past the 64 KiB pipe buffer" >&2
    return 1
  fi
  # The pipe form, run on the same list: the match comes first, grep -q exits
  # on it, and the producer is left writing into a closed pipe.
  if (set -o pipefail; printf '%s\n' "Cargo.toml" "$big" | grep -qx 'Cargo.toml'); then # pipe-early-exit: deliberate
    echo "self-test: the pipe form did not fail on a match first in a large list; the list does not exercise SIGPIPE" >&2
    failures=1
  fi
  # Each case: a name, the workflow, the path, and the lanes that must be true.
  while IFS='|' read -r name workflow first want; do
    cases=$((cases + 1))
    for last in true false; do
      if [[ "$last" == true ]]; then
        got=$(classify "$workflow" "$big"$'\n'"$first")
      else
        got=$(classify "$workflow" "$first"$'\n'"$big")
      fi
      got=$(grep '=true$' <<<"$got" | sed 's/=true$//' | paste -sd, - || true)
      if [[ "$got" != "$want" ]]; then
        echo "self-test: $name (match $([[ "$last" == true ]] && echo last || echo first) of 2000): got '$got', want '$want'" >&2
        failures=1
      fi
    done
  done <<'CASES'
a crate source runs the cargo lanes, the gate and the harnesses|ci|crates/openehr-rm/src/lib.rs|code,perf,semver,fuzz
a crate the harnesses reach only through another builds them|ci|crates/openehr-lang/src/lib.rs|code,perf,semver,fuzz
a crate the harnesses never build runs no harness build|ci|app/ferroehr/src/lib.rs|code,perf
a harness runs the harness build alone|ci|fuzz/fuzz_targets/aql_query.rs|fuzz
a nested manifest moves the cache|ci|crates/openehr-rm/Cargo.toml|code,perf,cache,semver,fuzz
the lockfile reaches the viewer, the gate and the cache|ci|Cargo.lock|code,viewer,perf,cache,semver
the cargo configuration moves the gate and the cache|ci|.cargo/config.toml|code,perf,cache
the sandbox viewer posture runs its viewer test|ci|deploy/hosted/ferroehr-viewer.sandbox.toml|deploy,code
any other script runs no lane|ci|scripts/watch/eu-acts.sh|
the quickstart's file runs its smoke test|ci|docker-compose.yml|deploy,quickstart
an attached overlay runs the smoke test|ci|docker-compose.terminology.yml|deploy,quickstart
the configuration for production runs the tests that follow the book|ci|ferroehr.production.toml|quickstart
an overlay no release attaches runs the probes alone|ci|docker-compose.replicas.yml|deploy
a page whose commands are run runs the smoke test|ci|website/book/src/getting-started.md|quickstart
any other page runs no lane|ci|website/book/src/index.md|
the script that stages the release's files runs the smoke test|ci|scripts/release/quickstart-files.sh|quickstart
the example document runs the smoke test|ci|deploy/quickstart/vital-signs.json|quickstart
the template of the example runs the smoke test|ci|corpus/templates/ckm/vital-signs.opt|quickstart,code
the deploy probe runs the deploy lane|ci|scripts/deploy-probe.sh|deploy
the hosted sandbox configuration runs the deploy lane|ci|deploy/hosted/ferroehr.sandbox.toml|deploy
the sandbox seed runs the deploy lane|ci|scripts/sandbox/reseed.sh|deploy
a body of the sandbox seed runs the deploy lane|ci|scripts/sandbox/seed/manifest.json|deploy
a deploy probe family runs the deploy lane|ci|scripts/deploy-probes/bootstrap.sh|deploy
the server Dockerfile reaches five lanes|ci|docker/Dockerfile|deploy,server_dockerfile,chart_boot,perf
the viewer Dockerfile reaches its own image lane|ci|docker/viewer/Dockerfile|deploy,viewer_dockerfile
the chart runs helm and chart boot|ci|deploy/helm/ferroehr/values.yaml|helm,chart_boot
the configuration tree reboots the chart|ci|app/ferroehr/src/config/mod.rs|code,chart_boot,perf
the ci recipe reaches its recipe lanes|ci|.github/workflows/ci.yml|viewer,helm,chart_boot,perf,workflows,cache,semver,fuzz
a VEX document runs the vex lane|ci|security/vex/rust.openvex.json|vex
the plan runs the gate alone|ci|perf/plan.toml|perf
the gate script runs the gate alone|ci|scripts/perf/gate.sh|perf
the callgrind ceilings run the instruction count|ci|perf/instructions.ceilings|perf,instructions
the access seed runs the gate alone|ci|scripts/perf/access-seed.sh|perf
the pin table runs the gate and the SemVer judge|ci|docs/VERSIONS.md|perf,semver
the SemVer judge runs its lane alone|ci|scripts/checks/semver.sh|semver
the drift check runs the drift lane alone|ci|scripts/checks/codegen-drift.sh|codegen
the codegen inputs run the drift lane alone|ci|scripts/vendor/codegen-inputs.sh|codegen
the viewer runs no gate|ci|app/ferroehr-viewer/src/lib.rs|code,viewer
the viewer's sign-in runs both providers|ci|app/ferroehr-viewer/src/http/handlers/auth.rs|code,viewer,viewer_sign_in
the gate before every page runs both providers|ci|app/ferroehr-viewer/src/http/middleware/signed_in.rs|code,viewer,viewer_sign_in
a page of the viewer runs one provider|ci|app/ferroehr-viewer/src/http/handlers/marks.rs|code,viewer
a book page builds the site|docs|website/book/src/index.md|docs
a benchmark record builds the site|docs|docs/benchmarks/access-path/record.json|docs
a crate source does not build the site|docs|crates/openehr-rm/src/lib.rs|
a server source runs conformance|conformance|app/ferroehr-rest/src/router.rs|conformance
the party statement runs conformance|conformance|docs/conformance/party/ferroehr/statement.json|conformance
the committed record runs conformance|conformance|docs/conformance/ferroehr/results.json|conformance
the record guard runs conformance|conformance|scripts/conformance-record.sh|conformance
a compose overlay runs conformance|conformance|docker/sut-terminology.yml|conformance
the pin runs conformance|conformance|scripts/lib/veredictum.sh|conformance
the recipe runs conformance|conformance|.github/workflows/conformance.yml|conformance
a viewer source runs no conformance|conformance|app/ferroehr-viewer/src/lib.rs|
CASES
  if [[ "$cases" -eq 0 ]]; then
    echo "self-test: the case list is empty" >&2
    failures=1
  fi
  for workflow in ci docs conformance; do
    got=$(classify "$workflow" "" | grep -c '=true$' || true)
    if [[ "$got" != 0 ]]; then
      echo "self-test: an empty list set $got $workflow lanes true" >&2
      failures=1
    fi
  done
  # The closure, on a tree of its own: the inline and the table form, a
  # target-specific and a build dependency are followed, a dev-dependency is
  # not, and a path that does not exist is refused.
  local tree
  tree=$(mktemp -d)
  mkdir -p "$tree/fuzz" "$tree/crates/a" "$tree/crates/b" "$tree/crates/c" "$tree/crates/d" "$tree/crates/e"
  printf '[dependencies]\na = { path = "../crates/a" }\nserde = "1"\n' >"$tree/fuzz/Cargo.toml"
  printf '[dependencies.b]\npath = "../b"\n\n[dev-dependencies]\nc = { path = "../c" }\n\n[target.%s.dependencies]\nd = { path = "../d" }\n\n[build-dependencies]\ne = { path = "../e" }\n' \
    "'cfg(unix)'" >"$tree/crates/a/Cargo.toml"
  printf '[dependencies]\na = { path = "../a" }\n' >"$tree/crates/b/Cargo.toml"
  for name in c d e; do
    printf '[package]\nname = "%s"\n' "$name" >"$tree/crates/$name/Cargo.toml"
  done
  got=$(fuzz_crates "$tree" | paste -sd, -)
  if [[ "$got" != "crates/a,crates/b,crates/d,crates/e" ]]; then
    echo "self-test: the fuzz closure is '$got', want 'crates/a,crates/b,crates/d,crates/e'" >&2
    failures=1
  fi
  printf '[dependencies]\nz = { path = "../z" }\n' >>"$tree/crates/e/Cargo.toml"
  if fuzz_crates "$tree" >/dev/null 2>&1; then
    echo "self-test: a path dependency that does not exist was accepted" >&2
    failures=1
  fi
  rm -rf "$tree"
  if classify nope "x" >/dev/null 2>&1; then
    echo "self-test: an unknown workflow was accepted" >&2
    failures=1
  fi
  [[ "$failures" -eq 0 ]] || return 1
  echo "change-lanes: self-test OK ($cases paths classified first and last in a 2000-path list, the pipe form fails on it, and the fuzz closure follows fuzz/Cargo.toml)."
}

case "${1-}" in
--self-test)
  [[ "$#" -eq 1 ]] || { echo "usage: $0 <ci|docs|conformance> < paths | --self-test" >&2; exit 2; }
  self_test
  ;;
ci | docs | conformance)
  [[ "$#" -eq 1 ]] || { echo "usage: $0 <ci|docs|conformance> < paths | --self-test" >&2; exit 2; }
  paths=$(cat)
  classify "$1" "$paths"
  ;;
*)
  echo "usage: $0 <ci|docs|conformance> < paths | --self-test" >&2
  exit 2
  ;;
esac

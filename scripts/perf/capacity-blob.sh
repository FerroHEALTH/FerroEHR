#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The capacity test's blob traffic (#5955), sourced by
# scripts/perf/capacity.sh and never run directly: commits that carry one
# DV_MULTIMEDIA of 64 KiB, 1 MiB or 32 MiB, and reads of each with
# `?expand_multimedia=true`, through the blob store the server writes to.
#
# Under CAPACITY_BLOB=1, `up` starts an S3-compatible store (the docker
# topology runs the SeaweedFS gateway docker-compose.yml pins for its s3
# profile, the native one takes the store CAPACITY_S3_URL names), creates its
# bucket, and runs every instance with [record.multimedia] on and a threshold
# below the smallest size, so all three go to the store. `seed` uploads the
# e-referral template, whose DV_MULTIMEDIA element carries the blob, and
# commits the blobs the reads take into CAPACITY_BLOB_EHRS EHRs of the
# population, after those the other groups take. Every blob has bytes of its
# own: each plan draws fresh random bytes, and each commit puts the next
# counter value in front of them, so no write finds its bytes already stored.
#
# The groups are blob_commit_<size> and blob_read_<size>; the sets are
# blob_<size> (one size, commit and read) and blobs (every size, weighted by
# BLOB_TABLE), which `beside` sends next to the mix from a second generator.
# No openEHR spec governs the blob store or its throughput: our own design.

# Each size: its label, its bytes, its weight in the set `blobs`, the blobs
# the seed commits for the reads, and the p99 SLO in milliseconds of its
# commit and of its expanded read (#5955).
#   size  bytes     weight  reads  commit  read
readonly BLOB_TABLE="
64k   65536     8       200    50      40
1m    1048576   4       100    150     100
32m   33554432  1       8      1500    1000
"
readonly BLOB_ON="${CAPACITY_BLOB:-0}"
[[ "$BLOB_ON" =~ ^[01]$ ]] || { echo "capacity: CAPACITY_BLOB is 0 or 1" >&2; exit 2; }
readonly BLOB_EHRS="${CAPACITY_BLOB_EHRS:-20}"
[[ "$BLOB_EHRS" =~ ^[1-9][0-9]*$ ]] || { echo "capacity: CAPACITY_BLOB_EHRS must be a positive count" >&2; exit 2; }
readonly BLOB_BUCKET=ferroehr-capacity
readonly BLOB_REGION=us-east-1
# Below the smallest size, so each one is offloaded.
readonly BLOB_THRESHOLD=16KiB
readonly CAP_S3=ferroehr-capacity-s3
readonly BLOB_TEMPLATE_PATH=corpus/templates/ckm/ereferral.opt
readonly BLOB_COMPOSITION_PATH=corpus/templates/ckm/ereferral.example.json
# The per-arrival counter whose value opens each committed blob: eight
# digits, which are two whole base64 quanta, so the blob decodes to its size.
readonly BLOB_COUNTER=blobn

# blob_sizes: the size labels, smallest first.
blob_sizes() {
  awk 'NF { print $1 }' <<<"$BLOB_TABLE"
}

# blob_field <size> <column>: one column of the size's row (2 bytes, 3
# weight, 4 reads, 5 commit SLO, 6 read SLO).
blob_field() {
  local size="$1" column="$2"
  awk -v s="$size" -v c="$column" '$1 == s { print $c }' <<<"$BLOB_TABLE"
}

# blob_set <what>: whether <what> is a blob group or a set of them.
blob_set() {
  local what="$1"
  [[ -n "$(blob_members "$what")" ]]
}

# blob_members <what>: "<group> <weight>" for each group a blob group or set
# sends, nothing for anything else.
blob_members() {
  local what="$1" size weight
  for size in $(blob_sizes); do
    case "$what" in
    blobs) weight=$(blob_field "$size" 3) ;;
    "blob_$size") weight=1 ;;
    "blob_commit_$size" | "blob_read_$size") echo "$what 1" && return 0 ;;
    *) continue ;;
    esac
    echo "blob_commit_$size $weight"
    echo "blob_read_$size $weight"
  done
}

# blob_group_slo <group>: its p99 SLO in milliseconds, none for a group
# that is not a blob group.
blob_group_slo() {
  local group="$1"
  case "$group" in
  blob_commit_*) blob_field "${group#blob_commit_}" 5 ;;
  blob_read_*) blob_field "${group#blob_read_}" 6 ;;
  *) return 1 ;;
  esac
}

# blob_server_env: the FERROEHR__ settings that point every instance at the
# store `up` recorded, none when the blob traffic is off.
blob_server_env() {
  [[ "$BLOB_ON" == 1 ]] || return 0
  local url
  url=$(state_get s3_server_url)
  printf '%s ' FERROEHR__RECORD__MULTIMEDIA__ENABLED=true \
    "FERROEHR__RECORD__MULTIMEDIA__THRESHOLD=$BLOB_THRESHOLD" \
    "FERROEHR__RECORD__MULTIMEDIA__S3__URL=$url" \
    "FERROEHR__RECORD__MULTIMEDIA__S3__BUCKET=$BLOB_BUCKET" \
    "FERROEHR__RECORD__MULTIMEDIA__S3__REGION=$BLOB_REGION"
  if [[ -n "${CAPACITY_S3_ACCESS_KEY:-}" ]]; then
    printf '%s ' "FERROEHR__RECORD__MULTIMEDIA__S3__ACCESS_KEY_ID=$CAPACITY_S3_ACCESS_KEY" \
      "FERROEHR__RECORD__MULTIMEDIA__S3__SECRET_ACCESS_KEY=${CAPACITY_S3_SECRET_KEY:?CAPACITY_S3_SECRET_KEY goes with CAPACITY_S3_ACCESS_KEY}"
  fi
}

# s3_image: the SeaweedFS gateway image docker-compose.yml pins for its s3
# profile, by digest.
s3_image() {
  local image
  image=$(awk '/^  seaweedfs:$/ { in_s = 1; next } in_s && /^    image: / { print $2; exit }' \
    "$CAPACITY_ROOT/docker-compose.yml")
  [[ "$image" == chrislusf/seaweedfs:*@sha256:* ]] || cap_die "docker-compose.yml names no pinned seaweedfs image"
  echo "$image"
}

# s3_bucket <url>: the bucket created on the store at <url> from this host
# (signed when CAPACITY_S3_ACCESS_KEY is set) and listed; a create the store
# answers for a bucket that exists is no failure.
s3_bucket() {
  local url="$1" k
  local -a sign=()
  [[ -n "${CAPACITY_S3_ACCESS_KEY:-}" ]] \
    && sign=(--aws-sigv4 "aws:amz:$BLOB_REGION:s3" --user "$CAPACITY_S3_ACCESS_KEY:${CAPACITY_S3_SECRET_KEY:?CAPACITY_S3_SECRET_KEY goes with CAPACITY_S3_ACCESS_KEY}")
  for ((k = 0; k < 30; k++)); do
    curl -sS -o /dev/null -X PUT ${sign[@]+"${sign[@]}"} "$url/$BLOB_BUCKET" 2>/dev/null || true
    curl -fsS -o /dev/null ${sign[@]+"${sign[@]}"} "$url/$BLOB_BUCKET?max-keys=0" 2>/dev/null && return 0
    sleep 2
  done
  cap_die "the bucket $BLOB_BUCKET never became listable at $url"
}

# s3_up: the store the servers write the blobs to, with its bucket. The
# docker topology runs the pinned gateway on the servers' network; the native
# one is given the URL of a store already running.
s3_up() {
  [[ "$BLOB_ON" == 1 ]] || return 0
  if [[ "$TOPOLOGY" == docker ]]; then
    docker run -d --name "$CAP_S3" --network "$CAP_NET" -p "127.0.0.1:58333:8333" \
      --cap-drop ALL --cap-add SETGID --cap-add SETUID --security-opt no-new-privileges:true \
      "$(s3_image)" server -s3 -dir=/data >/dev/null
    state_put s3_server_url "http://$CAP_S3:8333"
    state_put s3_url "http://127.0.0.1:58333"
    state_put s3_cpu "container:$(docker inspect -f '{{.Id}}' "$CAP_S3")"
  else
    local url="${CAPACITY_S3_URL:?CAPACITY_S3_URL names the S3 store the native topology writes blobs to}"
    state_put s3_server_url "$url"
    state_put s3_url "$url"
  fi
  s3_bucket "$(state_get s3_url)"
}

# s3_down: the docker topology's store removed with its volume.
s3_down() {
  [[ "$TOPOLOGY" == docker ]] || return 0
  # -v: the gateway's image declares its data directory a volume.
  docker rm -f -v "$CAP_S3" >/dev/null 2>&1 || true
}

# blob_composition <bytes> <nonce> <out>: the e-referral example with its
# DV_MULTIMEDIA carrying <bytes> bytes inline: the 8 base64 characters
# <nonce> (a counter value, or the placeholder of one) and the base64 of
# <bytes> - 6 fresh random bytes.
blob_composition() {
  local bytes="$1" nonce="$2" out="$3" prefix suffix
  local shape="$out.shape"
  jq -c --argjson n "$bytes" '
    (first(paths(objects and ._type == "DV_MULTIMEDIA")) // error("the composition holds no DV_MULTIMEDIA")) as $p
    | setpath($p; {_type: "DV_MULTIMEDIA", media_type: getpath($p).media_type, size: $n, data: "@BLOB@"})' \
    "$CAPACITY_ROOT/$BLOB_COMPOSITION_PATH" >"$shape"
  prefix=$(sed 's/@BLOB@.*//' "$shape")
  suffix=$(sed 's/.*@BLOB@//' "$shape")
  {
    printf '%s%s' "$prefix" "$nonce"
    head -c "$((bytes - 6))" /dev/urandom | base64 | tr -d '\n'
    printf '%s' "$suffix"
  } >"$out"
  rm -f "$shape"
}

# blob_one <size> <ehr> <n>: one blob of <size> committed into <ehr>, opened
# by the counter value <n>, and the line naming both on stdout.
blob_one() {
  local size="$1" ehr="$2" n="$3" body="$CAP_OUT_ABS/blob.$BASHPID.json" uid
  blob_composition "$(blob_field "$size" 2)" "$(printf 'S%07d' "$n")" "$body"
  uid=$(call POST "/ehr/$ehr/composition" application/json "$body" 201 | jq -er '.uid.value')
  rm -f "$body"
  printf '%s\t%s\n' "$ehr" "$uid"
}

# seed_blobs: the template the blobs ride in, and for each size the blobs
# its reads take, spread over the blob EHRs, four at a time; a size already
# seeded is kept, so a seed resumes.
seed_blobs() {
  [[ "$BLOB_ON" == 1 ]] || return 0
  local from=$((3 * SPREAD + CHART_EHRS)) held size reads want k ehr
  held=$(wc -l <"$PERF_OUT/access-population.ids" | tr -d ' ')
  ((held >= from + BLOB_EHRS)) \
    || cap_die "$held population EHRs hold no $((from + BLOB_EHRS)) for the other groups and the blobs: raise CAPACITY_POPULATION"
  sed -n "$((from + 1)),$((from + BLOB_EHRS))p" "$PERF_OUT/access-population.ids" >"$STATE/blob.ids"
  local status
  status=$(curl -sS -o /dev/null -w '%{http_code}' -X POST -H "authorization: $AUTH" \
    -H "content-type: application/xml" --data-binary "@$CAPACITY_ROOT/$BLOB_TEMPLATE_PATH" \
    "$SERVER_URL$BASE/definition/template/adl1.4")
  [[ "$status" == 201 || "$status" == 409 ]] || cap_die "uploading $BLOB_TEMPLATE_PATH answered $status"
  local -a ehrs
  mapfile -t ehrs <"$STATE/blob.ids"
  for size in $(blob_sizes); do
    reads=$(blob_field "$size" 4)
    [[ -f "$STATE/blob_$size.tsv" && "$(wc -l <"$STATE/blob_$size.tsv" | tr -d ' ')" == "$reads" ]] && continue
    : >"$STATE/blob_$size.tsv"
    for ((k = 0; k < reads; k++)); do
      ehr="${ehrs[$((k % ${#ehrs[@]}))]}"
      blob_one "$size" "$ehr" "$k" >>"$STATE/blob_$size.tsv" 2>>"$PERF_OUT/blob.log" &
      if (($(jobs -pr | wc -l) >= 4)); then wait -n || true; fi
    done
    wait || true
    want=$(wc -l <"$STATE/blob_$size.tsv" | tr -d ' ')
    [[ "$want" == "$reads" ]] \
      || cap_die "$want of $reads blobs of $size were committed: $(head -c 400 "$PERF_OUT/blob.log")"
  done
  echo "capacity: seeded $(blob_sizes | while read -r size; do printf '%s %s, ' "$(blob_field "$size" 4)" "$size"; done)blobs over $BLOB_EHRS EHRs"
}

# blob_vars <set> <dir>: the [vars] tables the set's entries name: the EHRs
# the commits take, the blobs each size's reads take, and the counter.
blob_vars() {
  local what="$1" dir="$2" group
  [[ -s "$STATE/blob.ids" ]] || cap_die "no blob is seeded: run \`capacity.sh up\` and \`capacity.sh seed\` under CAPACITY_BLOB=1"
  csv_rows "$dir/blob_ehr.csv" ehr "$STATE/blob.ids"
  row_var blob_ehr "$dir/blob_ehr.csv"
  printf '[vars.%s]\nkind = "counter"\nwidth = 8\n\n' "$BLOB_COUNTER"
  while read -r group _; do
    [[ "$group" == blob_read_* ]] || continue
    csv_rows "$dir/$group.csv" ehr,uid "$STATE/blob_${group#blob_read_}.tsv"
    row_var "$group" "$dir/$group.csv"
  done < <(blob_members "$what")
}

# blob_request <group>: the group's one entry. A commit carries a blob of
# fresh random bytes opened by the counter, into the next blob EHR; a read
# expands the next seeded blob of its size.
blob_request() {
  local group="$1" clinician body="$CAP_OUT_ABS/blob.$BASHPID.json"
  clinician=$(seed_value CLINICAL_AUTH)
  case "$group" in
  blob_commit_*)
    blob_composition "$(blob_field "${group#blob_commit_}" 2)" "{{$BLOB_COUNTER}}" "$body"
    plan_request "$group" POST "$BASE/ehr/{{blob_ehr.ehr}}/composition" 201 "$clinician" "$body" application/json
    rm -f "$body"
    ;;
  blob_read_*)
    plan_request "$group" GET "$BASE/ehr/{{$group.ehr}}/composition/{{$group.uid}}?expand_multimedia=true" \
      200 "$clinician"
    ;;
  *) cap_die "unknown blob group $group" ;;
  esac
}

# blob_plan_entries <set> <out>: the set's vars and its entries, each as many
# times per round as its weight, appended to the plan <out>.
blob_plan_entries() {
  local what="$1" out="$2" group weight entry k dir
  dir=$(dirname "$out")
  blob_vars "$what" "$dir" >>"$out"
  while read -r group weight; do
    entry=$(blob_request "$group")
    for ((k = 0; k < weight; k++)); do
      printf '%s\n\n' "$entry" >>"$out"
    done
  done < <(blob_members "$what")
}

# blob_record: the record docs/benchmarks/multimedia/record.json keeps, from
# the latest step of each size (arm none) and the latest `beside` of the two
# arms: per size its commits and expanded reads with their SLOs, the server's
# peak resident set and CPU; and, beside the blob traffic, each group's p99
# against its p99 alone.
blob_record() {
  [[ -f "$CAP_OUT_ABS/steps.jsonl" ]] || cap_die "no step has run"
  local revision="" image="${CAPACITY_IMAGE:-}"
  [[ -f "$STATE/image" ]] && image=$(state_get image)
  if [[ -n "$image" ]]; then
    revision=$(docker image inspect -f '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$image" 2>/dev/null || true)
  fi
  jq -s --arg image "$image" --arg revision "$revision" --arg perf "$(pin)" \
    --arg topology "$TOPOLOGY" --arg store "$( [[ "$TOPOLOGY" == docker ]] && s3_image || echo "${CAPACITY_S3_URL:-}")" \
    --arg threshold "$BLOB_THRESHOLD" --arg measured "$(date -u +%Y-%m-%d)" \
    --argjson sizes "$(awk 'NF { printf "%s{\"size\":\"%s\",\"bytes\":%s}", (n++ ? "," : "["), $1, $2 } END { print "]" }' <<<"$BLOB_TABLE")" '
    def latest($arm; $what): map(select((.arm // "") == $arm and .what == $what)) | last;
    def g($s; $name): ($s.groups[] | select(.group == $name)
      | {answered, rps: (if $s.measured_secs then .answered / $s.measured_secs else null end),
         p50, p95, p99, p99_spread, slo, server_p99});
    . as $all
    | {instrument: "scripts/perf/capacity.sh (CAPACITY_BLOB=1)", measured_on: $measured,
       image: $image, revision: $revision, ferrohealth_perf: $perf, topology: $topology,
       store: $store, threshold: $threshold,
       sizes: [$sizes[] | . as $z | ($all | latest(""; "blob_" + $z.size)) as $s | select($s != null)
         | $z + {base64_bytes: (4 * (($z.bytes + 2) / 3 | floor)), rate: $s.rate, runs: $s.runs,
             passed: $s.passed, host_load_1m: $s.host_load_1m, host_cores: $s.host_cores,
             commit: g($s; "blob_commit_" + $z.size), read: g($s; "blob_read_" + $z.size),
             server_rss_peak_bytes: $s.memory_peak.server_rss_bytes,
             server_cgroup_peak_bytes: $s.memory_peak.server_cgroup_bytes,
             server_cpu_ms_per_request: $s.server_cpu_ms_per_request}],
       beside: (($all | map(select(.arm == "alone")) | last) as $a
         | ($all | map(select(.arm == "beside" and .what == $a.what and .rate == $a.rate)) | last) as $b
         | if $a == null or $b == null then null else
             {what: $a.what, rate: $a.rate, runs: $a.runs, set: $b.beside.what, set_rate: $b.beside.rate,
              host_load_1m: ([$a.host_load_1m, $b.host_load_1m] | max), host_cores: $a.host_cores,
              alone_passed: $a.passed, beside_passed: $b.passed,
              groups: [$a.groups[] | . as $x | ($b.groups[] | select(.group == $x.group)) as $y
                | {group: $x.group, alone_p99: $x.p99, alone_spread: $x.p99_spread,
                   beside_p99: $y.p99, beside_spread: $y.p99_spread,
                   ratio: (if $x.p99 and $y.p99 then $y.p99 / $x.p99 else null end)}],
              blob_groups: $b.beside.groups}
           end)}' "$CAP_OUT_ABS/steps.jsonl"
}

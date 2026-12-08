# Blob store record

`record.json` holds one measurement of `DV_MULTIMEDIA` offload through the
OpenDAL blob store on the capacity harness (`scripts/perf/capacity.sh`, its
blob traffic in `scripts/perf/capacity-blob.sh`): commits that carry one blob
of 64 KiB, 1 MiB and 32 MiB, reads of each with `?expand_multimedia=true`, the
server's peak resident set per size, and the realistic mix with the blob
traffic sent beside it from a second generator. It names the image, its
commit, the store and the `ferrohealth-perf` version it was measured with.

**A measurement on a shared host.** The record states the host's load. Read
its absolute figures as indicative, and compare only figures taken in the
same session: the sizes against each other, the mix beside the blobs against
the mix alone. No openEHR specification governs the blob store or its
throughput: our own design.

## Running it

The docker topology runs the SeaweedFS S3 gateway `docker-compose.yml` pins
for its `s3` profile; the native one takes the store `CAPACITY_S3_URL` names,
with `CAPACITY_S3_ACCESS_KEY` and `CAPACITY_S3_SECRET_KEY` for one that signs
requests (MinIO, AWS S3).

```bash
export CAPACITY_TOPOLOGY=docker CAPACITY_BLOB=1 CAPACITY_REPEAT=3 CAPACITY_FRESH=1
export CAPACITY_IMAGE=ghcr.io/ferrohealth/ferroehr:main CAPACITY_PG_IMAGE=ferroehr-postgres:capacity
scripts/perf/capacity.sh up 1 && scripts/perf/capacity.sh seed && scripts/perf/capacity.sh snapshot
scripts/perf/capacity.sh step blob_64k 20
scripts/perf/capacity.sh step blob_1m 10
CAPACITY_DURATION=120 scripts/perf/capacity.sh step blob_32m 2
scripts/perf/capacity.sh beside mix 1000 blobs 13
scripts/perf/capacity.sh blob-record > docs/benchmarks/multimedia/record.json
scripts/perf/capacity.sh down
```

The committed record took its sizes and its `beside` comparison from two
sessions of 2026-12-07 on the same host, after a restart refused the first
session's `beside`: `blob-record` of the first output directory, with
`.beside` taken from the second (`jq --slurpfile b second.json '.beside =
$b[0].beside' first.json`). Each table compares runs of one session.

The `beside` comparison ran on the docker topology on Podman's virtual
machine under macOS, where each blob body crosses the machine's port
forwarding on the cores the server runs on, so it overstates the server's
own interference (#7225). The release benchmark campaign re-measures it
natively.

Each size runs from the seeded store with the server started afresh, so the
peak resident set of a size's runs is that size's own. The 32 MiB step runs
longer so each of its groups answers enough requests for a p99.

## What reads it

`scripts/render/multimedia-bench.sh` renders the tables the book's S3
multimedia page includes (`website/book/generated/multimedia-bench.md`,
render output and gitignored), so the published numbers come from this file
and are never typed by hand.

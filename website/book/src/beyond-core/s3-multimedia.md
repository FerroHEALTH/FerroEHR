# S3 multimedia

Clinical records sometimes carry large binary attachments (scanned documents,
images, waveforms) as `DV_MULTIMEDIA` values. Keeping big blobs inline in the
database bloats storage and slows queries. FerroEHR can offload large multimedia
blobs to any S3-compatible object store, Azure Blob Storage or Google Cloud
Storage, keeping a small content-addressed
reference in the composition, and re-materialize them on demand when a record is
read back.

<!-- toc -->

## How offload works

Offload is a commit-path transformation applied to `DV_MULTIMEDIA` nodes anywhere
in the tree, including a node's nested `thumbnail`, which is itself a multimedia
value:

1. A node **qualifies** only when it is purely inline (it has `data` and no
   `uri`) and its **decoded** byte length is **strictly greater** than the
   configured threshold. A value at or below the threshold stays inline; a value
   that references media elsewhere is stored verbatim, never touched. A value that
   brings `data` beside a `uri` of this server's own bucket, as an expanded read
   returns it, is offloaded again whatever its size.
2. The raw decoded bytes are written to the object store under a key that is the
   SHA-256 hash of those bytes, in lowercase hex. Because the key is the content
   hash, identical blobs deduplicate automatically and an upload whose key already
   exists is a no-op.
3. The node is rewritten in place: inline `data` is removed and replaced with a
   `uri` of the form `s3://<bucket>/<hash>`, plus an `integrity_check` (the same
   SHA-256 digest), an `integrity_check_algorithm` code phrase (`SHA-256`), and
   `size` set to the decoded byte length.

Uploads happen before anything is persisted, so a failed upload aborts the commit
and a record is never half-stored, so the version count is unchanged.

> [!NOTE]
> What lives where afterwards: the object store holds the blob bytes; the
> composition in PostgreSQL holds a compact, spec-legal `DV_MULTIMEDIA` that
> points at the blob by content hash. Everything stays canonical openEHR JSON:
> the `s3://` reference and the integrity fields are standard Reference Model
> attributes, not FerroEHR inventions. The digest appears twice in two
> encodings, because the model asks for it that way: `integrity_check` is a byte
> array, so canonical JSON renders it base64, while the `uri` spells the same
> digest as lowercase hex.

## Reading blobs back

By default a read returns the stored form, the compact reference. To get the
bytes back inline, ask for expansion on the read with `?expand_multimedia=true`.
It is available on the reads that can return externalized content: composition
and versioned-composition reads, `EHR_STATUS` and its versioned reads, and
directory (folder) reads.

The server fetches each of *its own* externalized blobs (only URIs of the exact
form `s3://<configured-bucket>/<hash>` count as its own, so a foreign `https://`
or other-bucket reference is left alone) **verifies the SHA-256 of the fetched
bytes against the key**, and only then re-inlines the `data`. A hash mismatch is a
hard error, so a corrupted or tampered blob is never quietly served.

An expanded value keeps its `uri` and integrity fields alongside the restored
`data`: it is both inline and external, which is spec-legal and means a
subsequent commit of that same body re-offloads cleanly.

### An image the object store has lost

An expanded read answers `200` with every image that is there. An image the object
store does not hold stays as it is stored: it has its `uri` and `alternate_text`, and no
`data`. The answer counts such images in the header `ferroehr-notices: image-missing=1`,
so do not take a document with that header for complete. A browser application sees the
header only when `[api.cors] expose_headers` lists `ferroehr-notices`. Show an image that
has a `uri` and no `data` as missing, whether the header is there or not. The server logs a warning with the
`uri` for each, and adds one to the counter `multimedia_images_lost_total`.

An image counts as lost only when the store answers that it does not hold it, and the
server can list the bucket. When the store does not answer, when the bucket itself is
missing, and when the bytes of an image do not match its digest, the read answers `500`.
So the server's key needs the right to list the bucket (`s3:ListBucket`, or `List` in an
Azure SAS token). Without it no image counts as lost: the read answers `500`, and the log
says once that the object store refused the server's key.

After a restore, look at which images are missing:

- **Every image is missing:** the bucket has the right name and not its content, for
  example because it was made anew. Restore the content of the bucket.
- **Every expanded read answers `500`:** the server cannot reach the bucket, or it does
  not exist.
- **Images come back with their `uri` alone, and no header counts them:** the server is
  configured with a bucket of another name than the one in the `uri`. It takes those
  images for references to another place.
- **Some images are missing:** `ferroehr db sweep-blobs --list` names them, see
  [Find versions whose blob is gone](#find-versions-whose-blob-is-gone).

## A document that names an image without bringing it

A document can carry the `uri` of an image alone, as a read without
`expand_multimedia` returns it. For a URI of this server's own bucket FerroEHR looks
at what you may read, and then asks the object store, before it stores the document:

- **You may read a document of the same EHR that holds the image,** by your access and by
  the `composition-` scopes of your token, or an earlier version of the same CONTRIBUTION
  brings it: the document is stored.
- **For any other image** the answer is `422` and nothing is stored, whether the object
  store holds it or not. Send the image as `data`, without `uri`. That also holds for a
  document of a new EHR and for a party. FerroEHR looks at the newest 200 documents of the
  EHR that hold the image.
- **The store has lost it:** a document that names it anew is a `422` too.
- **An earlier version of the same document that you may read names it too,** and the store has lost it: the
  new version is stored, so a correction never fails for a lost image. The answer says
  `ferroehr-notices: image-missing=1`, and the
  [notices](../using-the-api/resources.md#codes-nobody-could-check) of a composition's
  version name the `uri`. A party keeps no notices: for one the server writes a warning
  to its log.
- **The `attested_view` of an attestation** follows the same rule as a document, and one
  that names a lost image is a `422`. A read gives the view as it is stored: only the
  content of a version is expanded.
- **Its `size` is not the length of the image:** a document that names it anew is a `422`
  that gives both lengths. A new version that carries the image on is stored, and a read
  expands it: the digest proves the image.
- **`data` beside the `uri` of another image** is a `422`: the two contradict each other.

A URI of any other place is a reference outside the record (RM `DV_MULTIMEDIA.uri`).
FerroEHR stores it as it is and does not look there. When the object store gives no answer
for a newly named image, the commit is refused with `503` and a `Retry-After` of 30 seconds. An
import follows its own rule ([Messaging](messaging.md)). No openEHR specification governs
where an image is kept: this is FerroEHR's own design.

If the object store is unreachable, both halves of the path fail loudly rather
than losing content: a commit that needs to offload is refused `500` and nothing
is written, and an expanded read of an already-offloaded record is refused `500`. A
read **without** `expand_multimedia` still answers `200`; it never touches the
store.

## A blob deleted beside a commit

A blob is stored once, so two patients can have the same one. When the erasure
of one of them deletes it while a commit for the other is under way, that commit
is refused with `503` and nothing of it is stored. Send the request again with
the content in it: the blob is uploaded again and the version is stored with it.
A commit that ended first keeps the blob.

The erasure notes in its own transaction which blobs have to go, in the table
`blob_collected`, and they go before it answers. When the request is cut, the
object store does not answer or the server stops, each server goes on with them
every five minutes. Until the store has said
that such a blob is deleted, a commit that names it can get the `503` for up to
ten minutes. Its `Retry-After` is as long as the deletion has run so far, and never longer
than what is left of the ten minutes. The server removes the note on a deleted blob, which holds its digest,
after a day.

While the store refuses to delete, for example because the server's key may not (`403`),
the blob stays there. The server tries again every five minutes and logs the warning
`images of erased records are still in the object store` each time: watch for it, because
the erasure is not finished until it stops.

If your bucket keeps old versions of its objects, a deleted blob stays there as an
old version. Set a lifecycle rule that removes those.

## Blobs nothing references


A commit uploads its blobs before it writes the version that references
them. A commit that fails after the upload leaves its blob in the bucket
with nothing pointing at it. A physical delete collects the blobs of what it
deletes, but nothing collects these on its own.

`ferroehr db sweep-blobs` finds them. It lists the bucket, sets aside every
blob younger than `orphan_grace` (default one hour), checks the rest against
the references of every stored version in the clinical and the party
database, and names the ones no version references:

```sh
ferroehr db sweep-blobs            # lists what it would delete
ferroehr db sweep-blobs --apply    # deletes them
```

It is safe to run while the servers serve. A blob inside the grace period
is never deleted, so an upload whose commit is still running is left alone.
A commit that stores bytes the bucket already holds writes the blob again
when it is older than half the grace period, which makes it young again, so
a blob a commit is about to reference is never old enough to be swept. Keep
`orphan_grace` well above your longest commit.

The sweep stops at the first failure and says which step failed: a listing
or a reference read that fails deletes nothing, and a failed delete leaves
the earlier deletes done, so a second run finishes the rest. Run it from a
scheduled job, for example a Kubernetes `CronJob` with the server's image
and configuration.

## Find versions whose blob is gone

`ferroehr db sweep-blobs` compares the other way round too. It says how many places in
stored versions name a blob the bucket does not hold, and how many blobs are named in
another bucket, for example after you renamed it: it looks in the configured one only.
It changes nothing about them, and its exit status stays `0`.

To see which versions they are, run it once by hand with `--list`:

```sh
ferroehr db sweep-blobs --list missing-images.txt
```

It writes one line for each place to that file, which must not exist yet and which only
you can read, and ends with exit status `3` when there is one. The lines name records,
so keep the file as you keep them, and leave `--list` out of a scheduled job:

```text
EHR 7d44b88c-4199-4bad-97dc-d78268e01398, version 0826851c-c4c2-4d61-92b9-410fb8275ff0::cdr.example.com::1, /content[openEHR-EHR-OBSERVATION.imaging_exam_result.v1]/data/items[at0005]/value: 9f86d081…
```

FerroEHR up to v6.0.0-rc19 could cause this: the erasure of one patient deleted a blob
that a commit for another patient was reusing at that moment. A blob that somebody
deleted in the bucket shows up in the same way. To repair it:

- **From the sender.** The system that sent the image often still has it. Have it send
  the document again as a new version. The bytes are stored under the same key, so
  every version that names the blob has it again.
- **From a backup of the bucket.** Copy the object back under the key its line ends
  with. Copy only the keys the list names, because a backup also holds the images of
  patients you erased since.

If neither has it, tell the author of the document that its image is lost.

## Turning it back off

`enabled` governs **new offloads**, not access to old ones. Switching it back to
`false`:

- New commits keep large `DV_MULTIMEDIA` **inline**, byte-identical, with no
  dependency on the object store. Nothing else about the request or the record
  changes.
- Records that were **already** offloaded keep their `s3://` reference and stay
  fully readable: `?expand_multimedia=true` still fetches, verifies and re-inlines
  them, as long as an `endpoint` is still configured. Content this server
  externalized does not become unreachable because a switch was flipped.

> [!WARNING]
> **Removing the `endpoint` as well is the decision that matters.** With no store
> reachable at all, an expansion request against an already-offloaded record
> **fails**, and does not quietly answer `200` with the compact reference. The
> bytes are still in your bucket and still reachable with an S3 client; the API
> refuses rather than pretending the request was honoured. So decide what happens
> to the blobs already in the bucket before you remove the endpoint, not before
> you flip `enabled`.

One slim-build caveat: a binary built without the `multimedia` feature has no
object-store code at all, so it serves the stored compact reference and does not
refuse the expansion. Do not read externalized records with a slim binary.

## Enabling it

Offload is off by default. The keys live under `[record.multimedia]` and the S3 settings under
`[record.multimedia.s3]`; the full tables with
every default and its meaning is on
[Integrations](../installation/config-integrations.md#recordmultimedia). The essentials:

| Environment variable | Default | Meaning |
|---|---|---|
| `FERROEHR__RECORD__MULTIMEDIA__ENABLED` | `false` | master switch |
| `FERROEHR__RECORD__MULTIMEDIA__THRESHOLD` | `262144` (256 KiB) | offload blobs larger than this; smaller stay inline |
| `FERROEHR__RECORD__MULTIMEDIA__S3__URL` | unset | S3 endpoint URL; unset uses the AWS endpoint of the region |
| `FERROEHR__RECORD__MULTIMEDIA__S3__BUCKET` | `openehr-multimedia` | target bucket |
| `FERROEHR__RECORD__MULTIMEDIA__S3__REGION` | `us-east-1` | S3 region, required even for non-AWS endpoints |
| `FERROEHR__RECORD__MULTIMEDIA__S3__ACCESS_KEY_ID` | unset | access key id |
| `FERROEHR__RECORD__MULTIMEDIA__S3__SECRET_ACCESS_KEY` | unset | secret key (or `…__SECRET_ACCESS_KEY_FILE` for a mounted secret) |

With both the access key and the secret unset, the client runs unsigned
(anonymous), the mode a local development SeaweedFS gateway accepts with no
credentials. Set both to make signed requests against a real store.

### Azure Blob Storage and Google Cloud Storage

Set `backend = "azblob"` or `backend = "gcs"` to keep the blobs in Azure Blob
Storage or Google Cloud Storage instead. Each has its own table,
`[record.multimedia.azblob]` and `[record.multimedia.gcs]`, described on
[Integrations](../installation/config-integrations.md#recordmultimediaazblob):

```toml
[record.multimedia]
enabled = true
backend = "azblob"

[record.multimedia.azblob]
account_name = "examplestorage"
container = "openehr-multimedia"
account_key_file = "/run/secrets/azure-account-key"
```

```toml
[record.multimedia]
enabled = true
backend = "gcs"

[record.multimedia.gcs]
bucket = "openehr-multimedia"
credential_file = "/run/secrets/gcs-service-account.json"
```

Azure takes the account key or a SAS token; Google Cloud Storage takes a
service account key file. Neither reads credentials from the environment or a
metadata service. The records keep the `s3://<bucket>/<hash>` form on every
backend, with the container or bucket name. As with S3, the container or bucket
must exist before you enable the integration.

An enabled integration is refused at **boot** when its `endpoint` is set but
blank, relative, or carrying a scheme other than `http` or `https`. That case is
easy to reach by accident (an unset Compose variable expanding to nothing, an
empty Helm value, a bare `host:port`) so it is refused where an operator can
still act on it, rather than at the first multimedia commit.

> [!WARNING]
> **The bucket must already exist.** The server never creates it, and a missing
> bucket is not distinguishable on the wire: S3 answers a `PUT` into a bucket that
> does not exist with `403 AccessDenied`, not `404 NoSuchBucket`. So every
> multimedia commit fails `500` and the log says `Access Denied`, which reads
> like a credentials problem and is not one. Create the bucket before you enable
> the integration; the SeaweedFS recipe below shows the one-liner.

> [!WARNING]
> Offloaded blobs are PHI. In production the bucket must be private, encrypted,
> and reached over HTTPS (an `https://` `url`). The server takes its S3 keys from
> the configuration only, never from instance metadata or the environment.
> See [Operations](../operations.md) for the deployment-side security posture.

> [!NOTE]
> Externalization is also a **cargo feature** (`multimedia`), on in the published
> images and any default build. A slim `--no-default-features` build contains none
> of the object-store code and **refuses to boot** with `record.multimedia.enabled = true`
> rather than silently storing every blob inline; see
> [From source → Build features](../installation/from-source.md#build-features).

### On Kubernetes

Every key above is reachable as `config.record.multimedia.*`
([Any server setting is reachable](../installation/kubernetes-integrations.md#any-server-setting-is-reachable));
the credentials go through `secrets.*`, which the chart mounts as files. A
credential set inline under `config:` fails the render, naming the `secrets:`
key that carries it:

```yaml
# values.yaml
config:
  record:
    multimedia:
      enabled: true
      threshold: 256KiB
      s3:
        url: https://s3.example.com
        bucket: openehr-multimedia
secrets:
  multimediaAccessKeyId: "AKIA…"
  multimediaSecretAccessKey: "…"
```

For Azure Blob Storage, set `backend: azblob` and the account under
`config.record.multimedia.azblob`, and the key in
`secrets.multimediaAzureAccountKey` (or a SAS token in
`secrets.multimediaAzureSasToken`). For Google Cloud Storage, set
`backend: gcs` and the bucket under `config.record.multimedia.gcs`, and the
service account key file, whole, in `secrets.multimediaGcsCredential`.

**Before you enable it:** the bucket must exist (nothing in the chart creates it)
and, if the chart's default-deny egress policy is on, an egress rule must admit
the endpoint. **To turn it off**, set `config.record.multimedia.enabled: false` and leave
the backend's `url` in place so already-externalized content stays readable (see
[Turning it back off](#turning-it-back-off)).

## Quick setup with SeaweedFS

Any S3-compatible store works: AWS S3, MinIO, SeaweedFS. SeaweedFS is a light
option for development and testing: its S3 gateway needs no credentials.

**Step 1, create the bucket.** The gateway starts with no buckets at all, and
nothing in it creates one. Against an unauthenticated development gateway a bare
`PUT` on the bucket path is enough:

```bash
curl -X PUT http://127.0.0.1:8333/openehr-multimedia
curl -s http://127.0.0.1:8333/            # the bucket now appears in ListAllMyBuckets
```

The [Compose stack](../installation/compose.md) does this for you: the `s3`
profile brings up the gateway plus a `seaweedfs-init` service that performs
exactly that `PUT` once the gateway is healthy, reading the same bucket variable
the server does so the two cannot disagree. This step is only for a gateway you
run yourself.

**Step 2, point the server at the gateway** and allow plain HTTP for local use:

```bash
export FERROEHR__RECORD__MULTIMEDIA__ENABLED=true
export FERROEHR__RECORD__MULTIMEDIA__S3__URL=http://127.0.0.1:8333
export FERROEHR__RECORD__MULTIMEDIA__S3__BUCKET=openehr-multimedia
```

The same exports drive the Compose stack, which passes the whole
`FERROEHR__RECORD__MULTIMEDIA__*` set through from your shell; only the endpoint changes,
to the in-network hostname `http://seaweedfs:8333`.

**Step 3, check what the server actually took.** `/management/env` reports the
effective configuration, which is the quickest way to catch a variable that never
arrived:

```bash
curl -s -u ferroehr:ferroehr http://localhost:8080/management/env | jq .multimedia
```

The secret access key is masked there. `access_key_id` is **not** masked, and
deliberately so: it is an identifier rather than a credential, and seeing it is
how you confirm which key the server is actually using.

With the switch on and the bucket present, large `DV_MULTIMEDIA` values committed
through the ordinary composition APIs (see
[Using the API](../using-the-api/index.md)) are offloaded automatically. Nothing
about the request or the stored record changes except the size of what lives in
the database.

> [!NOTE]
> Base64 inflates a blob by about a third on the wire, and the whole request body
> is still subject to the request-body limit (`api.body_limit` on the
> clinical surface, `server.body_limit` everywhere); a
> composition that exceeds it is refused `413` before offload is ever considered.
> See [`[server]`](../installation/config-server.md#server).

## What offload costs

The capacity harness ([Capacity](../capacity.md)) measures the blob store
under `CAPACITY_BLOB=1`: commits that carry one `DV_MULTIMEDIA` of each of
three sizes in an e-referral composition, reads of each with
`?expand_multimedia=true`, and the realistic mix with that blob traffic sent
beside it by a second generator. The record is
`docs/benchmarks/multimedia/record.json`, written by
`scripts/perf/capacity.sh blob-record`; its README states the procedure. No
openEHR specification governs the blob store or its throughput: these are
FerroEHR's own targets and measurement.

{{#include ../../generated/multimedia-bench.md}}

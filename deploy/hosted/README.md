# The hosted sandbox (sandbox.ferroehr.eu)

sandbox.ferroehr.eu is the public demo: the viewer as the landing
surface over a live CDR, the demo credentials `ferroehr` / `ferroehr`, demo
data wiped nightly. This directory is the whole deployment posture, mirrored
from Veredictum's `deploy/hosted` (#2974).

The app box serves two names: `sandbox.ferroehr.eu` (the viewer and the CDR)
and `launch.ferrohealth.eu`, the SMART on openEHR launcher, whose CDR is this
sandbox (#7452, below).

## Why a box, and not a platform

The sandbox used to run on Vercel's container platform, and the platform kept
fighting the server: instances scale in and out under a request model, boots
re-run the migrations on visitor traffic, and the nightly reset had to promote
whole deployments to get one fresh boot (#2941, #2947, #2948 are the
workaround trail — and it was slow). So the sandbox runs on one machine that
does not stop. The cost of that choice is ownership: the firewall, the
certificate, the deploy path and the answer to "is it up" are all things this
directory states.

## The machines

Two Hetzner **CX33** servers — 4 shared vCPU, 8 GB RAM, 80 GB NVMe SSD, 20 TB
included traffic each; €8.49/month net apiece (€0.0136/h, DE list price since
15 June 2026,
<https://docs.hetzner.com/general/infrastructure-and-availability/price-adjustment/>) —
in Nuremberg (`eu-central`), joined by a private network
(`ferroehr-sandbox-net`, 10.0.0.0/24) and a spread placement group (different
physical hosts, so one host failure never takes both):

- **The app box** (`ferroehr`, 167.233.172.220 / 2a01:4f8:1c16:5d4::/64,
  private 10.0.0.3): the CDR, the viewer and Caddy, FerroTERM (the
  terminology server, on the compose network only: no port, no Caddy route,
  the CDR its only caller, #3304), and FerroPIX (the IHE patient identity
  source the CDR resolves patients through, on loopback only, #4242) with the
  development token issuer both of them trust — provisioned once from
  `cloud-init.yaml`, resized in place from the original CPX22 on 2026-09-01.
  Beside them runs the SMART on openEHR launcher, as a compose project of its
  own (below). The compose memory limits are sized for this box (the budget below); on a
  resize they move with it, and neither is a code change.
- **The database box** (`ferroehr-sandbox-postgres`, 2.28.64.110 /
  2a01:4f8:1c16:c964::/64, private 10.0.0.2): the published
  `ferroehr-postgres` image (PostgreSQL 19), provisioned once from
  `cloud-init-postgres.yaml` on 2026-09-01 (#3015) and recreated on
  PostgreSQL 19 on 2026-11-22 (#6301). It holds two databases:
  `ferroehr` for the CDR and `ferropix` for FerroPIX, each with its own
  role. PostgreSQL binds to the
  private address alone; the public side carries key-only SSH and nothing
  else. `postgres.ferroehr.eu` names the PUBLIC address for SSH and
  operations — its 5432 never answers, by design.

### Database TLS

The database box serves TLS 1.3 alone, and both clients verify it (#7115):
every URL ends in `?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt`,
and `pg_hba.conf` admits the private network with `hostssl` and refuses
every other connection with `hostnossl all all all reject`.

- **The certificate.** A sandbox CA made on the box, whose key is deleted
  once it has signed, and a server certificate for `IP:10.0.0.2`, valid for
  397 days. They live in `/opt/ferroehr-postgres/tls/`: `ca.crt` and
  `server.crt` at 0644, and `server.key` at 0600, owned by 999:999, the
  image's postgres user. Make them in a one-shot container of the database
  image with no network:

  ```sh
  cd /opt/ferroehr-postgres && mkdir tls
  docker run --rm --network none --user 0:0 -v "$PWD/tls:/tls" --entrypoint sh \
    "$(docker inspect --format '{{.Config.Image}}' ferroehr-sandbox-postgres)" -ec '
    w=$(mktemp -d)
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 3650 \
      -subj "/CN=FerroEHR sandbox database CA" -addext basicConstraints=critical,CA:TRUE \
      -addext keyUsage=critical,keyCertSign,cRLSign -keyout $w/ca.key -out /tls/ca.crt
    openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
      -subj /CN=10.0.0.2 -keyout /tls/server.key -out $w/s.csr
    printf "subjectAltName=IP:10.0.0.2\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n" > $w/s.ext
    openssl x509 -req -in $w/s.csr -CA /tls/ca.crt -CAkey $w/ca.key \
      -set_serial 0x$(openssl rand -hex 8) -days 397 -extfile $w/s.ext -out /tls/server.crt
    chown 999:999 /tls/server.key /tls/server.crt
    chmod 0600 /tls/server.key; chmod 0644 /tls/server.crt /tls/ca.crt'
  ```

  The container's `/tmp`, which holds the CA's key, goes with the container.
- **The app box** keeps `tls/ca.crt` as `/opt/ferroehr-sandbox/db-ca.crt`,
  which the compose file mounts into the CDR, its one-shot jobs and FerroPIX,
  and which the deploy script's `wipe` verb mounts into its `psql`.
- **Renewal, every 397 days.** The server certificate of 2026-12-06 expires
  on 2028-01-07. Make a new set with the command above, copy the new
  `ca.crt` to the app box, recreate the database container (`docker compose
  up -d`), then recreate the CDR and FerroPIX on the app box.

The connection strings (`DATABASE_URL` for the CDR, `FERROPIX_DATABASE_URL`
for FerroPIX) and FerroPIX's sealing key (`FERROPIX_DATA_KEY`) live in the
app box's `.env` and nowhere else; CI never holds them. The release deploy
lane touches the APP box only — the
database box has no deploy lane, and its image moves by hand.
`cloud-init-postgres.yaml` pins
`ghcr.io/ferrohealth/ferroehr-postgres:5.6.0@sha256:7e4ee7a8a18a5bd3bf4c1b03afd9f584131f717d088cd6844a4a845ece6a9c1b`
as the `FERROEHR_POSTGRES_IMAGE` default, a release tag and its index digest
(`scripts/checks/compose-image-tags.sh` holds the two to the same reference).
The pin moves after a release publishes, since the digest exists only then,
and step 6 of the rollout script below moves the box onto it within one
major. No release carries PostgreSQL 19 before v6.0.0, so until that cut
moves the default, the box's `/opt/ferroehr-postgres/.env` sets
`FERROEHR_POSTGRES_IMAGE` to the PostgreSQL 19 image built from `main`
(`ghcr.io/ferrohealth/ferroehr-postgres:main@sha256:7d71098414533dadb712d01a4ca5846a1b1a88b11dfcbffec6e6a8a2bcd59fd2`,
the build of 69ae480).

Two operational lessons, learned live at the cutover and load-bearing:

- **A `DATABASE_URL` change needs `docker compose up -d` (a recreate), never
  `docker compose restart`** — restart reuses the container's original
  environment, so the CDR keeps talking to the old database while readiness
  honestly reports UP about the wrong server.
- **The app box's `.env` was fed into the CDR container wholesale**, and the
  CDR's strict boot sweep refuses any `FERROEHR_*` name its release does not
  know — an `.env` line staged for a FUTURE release kept the CURRENT one
  from booting. The compose file now hands the CDR `DATABASE_URL` alone; the
  rest of `.env` is compose substitution, read by no container's sweep. A
  line a container of the running posture does receive is still staged
  commented out until the release that knows it.

## The memory budget (app box)

A CX33 has 8 GB, of which the kernel reports about 7.6 GiB. The compose
limits, with what each used on 2026-10-27 in the local rehearsal of #4242
(idle after a full seed, without the SNOMED CT and LOINC indexes):

| Service | Limit | Measured |
|---|---|---|
| CDR | 3072m | 34 to 213 MB |
| FerroTERM | 1536m | 26 MB with the seed alone; the SNOMED CT International index adds about 702 MB resident (#3304) |
| viewer | 1024m (was 1536m) | 6 MB |
| FerroPIX | 512m (FerroPIX's chart default) | 4 MB |
| development issuer (JVM) | 256m | 136 to 144 MB |
| Caddy | 128m | 13 MB |
| SMART on openEHR launcher (its own project, #7452) | 512m | not yet running |
| **Total** | **7040m** | |

That leaves about 0.7 GiB for the OS, Docker and the page cache. On
2026-12-10 (6.0.0-rc7) the box used 1.9 GiB of its 7.6 GiB, so the limits
are far above use. The launcher's limit lives in its own compose file, and
this table is where the box's sum is kept. The one-shots
(`identity-issuer-ready`, `ferropix-seed`) live for seconds and carry no limit. The CDR stores its default demographic definitions itself as it boots.

## What is in this directory

| File | What it is | How the box gets it |
|---|---|---|
| `cloud-init.yaml` | A fresh box to serving state on first boot: the `deploy` user, key-only SSH, both firewalls, unattended upgrades, Docker, capped logs, and the one command the CI key may run | the server's user data at creation, once |
| `docker-compose.yml` | What runs on the box: the CDR and the viewer with their healthchecks and memory limits, behind Caddy | baked into the ferroehr image at `/opt/sandbox-posture/`, and `deploy.sh` installs it from the image it pulled |
| `Caddyfile` | Automatic TLS, and the routing table (the CDR owns `/ferroehr/*`, `/health*`, `/management*`, `/.well-known/*`; the viewer is everything else) | the same way; a change to it restarts Caddy |
| `ferroehr.sandbox.toml` | The CDR's sandbox posture (demo user, admin API on per #2965, management off) | the same way |
| `ferroehr-viewer.sandbox.toml` | The viewer's sandbox posture | the same way |
| `ferropix.sandbox.toml` | FerroPIX's sandbox posture: the loopback base, the development issuer, the synthetic identifier domain `urn:oid:2.999.1.1` fed by `sandbox-source`, and the pseudonymisation domain `urn:oid:2.999.7.1` whose consumer is the CDR (`ferroehr`) | the same way |
| `ferropix-seed.sh` | The one-shot that registers the demo patients with FerroPIX (ITI-104) and answers their pseudonyms (ITI-83); the deploy script's `identities` verb runs it | baked into the image; the compose file mounts the image into the one-shot, so `deploy.sh` never handles it |
| `sandbox-ferropix-rollout.sh` | The operator's script for the FerroPIX rollout on both boxes (below) | never. The operator runs it from a checkout of the tag the sandbox serves |
| `env.example` | A copy-to-`.env` template: the DB box's private-network DSNs, FerroPIX's sealing key, the image references and the FerroTERM index list | never. `.env` is the operator's file, written by hand on the box (the rollout script writes the FerroPIX lines, and the `release` verb moves the two image lines to `:latest`) |
| `cloud-init-postgres.yaml` | The DATABASE box, fresh to serving state: the `deploy` user, key-only SSH, both firewalls, Docker, and the `ferroehr-postgres` compose posture bound to the private address | the DB server's user data at creation, once |
| `ferroterm-index.env` | The record of the terminology index the box carries: its artifact layout, the `ferroterm-build` version and the editions. `scripts/checks/ferroterm-index-layout.sh` refuses a FerroTERM pin in `docker-compose.yml` whose layout differs | never. The index is built off-box and copied by the operator (below), and this file changes in the same pull request as the pin |
| `docker/terminology/seed/` and `docker/terminology/hl7/` (in the repository) | The licence-free shaped code systems, and HL7's value set of the care roles (CC0 1.0), that FerroTERM serves on the box | baked into the ferroehr image at `/opt/sandbox-posture/terminology/`; the compose file mounts it into FerroTERM straight from the image, so `deploy.sh` never handles it |

The box holds **no checkout of this repository** and fetches nothing from it
over the network: the posture travels inside the published ferroehr image, so
a posture change arrives at a release, with that artifact's provenance. The
`hosted-deploy-script` CI job extracts `deploy.sh` out of `cloud-init.yaml`
and shellchecks it, and checks that `docker/Dockerfile` bakes every posture
path the script reads and every path the compose file reads out of the image.

## A script that acts on the sandbox runs at the release the sandbox serves

The box runs the latest stable image, and `main` moves its routes, corpus and
pins ahead of that release (#4333 moved FerroEHR's own routes from
`/ferroehr/rest/openehr/v1` to `/ferroehr/rest/extensions/v1`). So every
script that addresses the sandbox reads the version the box serves
(`solution_version` on the ITS-REST system `OPTIONS /ferroehr/rest/openehr/v1`)
and runs from the tag of that version, or refuses and names the tag to check
out (#4372):

- the nightly reseed checks out `v<version>` for its seed (below);
- `sandbox-ferropix-rollout.sh` refuses to run from a checkout whose workspace
  version is not the served one, so the routes it probes and the `deploy.sh`
  it installs are that release's;
- the workflows that call `deploy.sh` verbs run from `main`, while the
  `deploy.sh` on the box does not update itself. Each caller first asks the
  box's copy for its `verbs` (`.github/actions/deploy-verbs`) and refuses a
  verb the copy lacks, naming the fix. A verb keeps its name, input and output
  for good, and a changed meaning is a new verb;
  `scripts/checks/hosted-deploy-script.sh` holds every verb a caller names to
  the list the committed script offers.

## How a deploy happens

`.github/actions/hosted-deploy` is the only thing that deploys, and it carries
every step. Three callers:

1. **A real release** — the `sandbox` job in `release.yml`, after scan-and-tag
   moves `:latest`. A prerelease moves no `:latest`, so it deploys nothing.
   The job wipes the schemas FIRST (verb `wipe`), then deploys with verb
   `release`, which first moves the two image lines of the box's `.env` to
   the `:latest` release pointer (below): the recreate
   is the fresh boot that migrates the empty database, so a release that
   changes the storage generation lands too (the v4.3.1 image refused the
   first-generation database it found, #3467). The `sandbox-reseed` leg then
   seeds only.
2. **A manual `workflow_dispatch`** of `.github/workflows/hosted-deploy.yml`.
   It wipes nothing: a redeploy of the same image keeps the day's demo data.
3. **The reseed** (`sandbox-reseed.yml`, nightly; the release calls it
   seed-only) — verbs `wipe` (drop the CDR's five schemas on the private
   database box, plus the four superseded first-generation ones a box seeded
   before the storage rewrite still carries, with the DSN this box already
   holds and `psql` from the `ferroehr-postgres` image `FERROEHR_POSTGRES_IMAGE`
   names in the app box's `.env` by tag and index digest, the image the
   database box runs; the verb refuses while that line names no digest),
   `deploy` (as above: the CDR boots fresh on the wiped store, re-runs
   its migrations and stores its default definitions; #5406) and `identities`
   (below).

The deploy key is restricted on the box to `deploy.sh` (`restrict` and
`command=` in `cloud-init.yaml`, so it opens no shell, pty or forwarding),
which reads `SSH_ORIGINAL_COMMAND` and accepts exactly
`deploy`, `release`, `restart`, `wipe`, `identities` and `verbs` (the list of the verbs
the copy offers, which each caller reads first). The lane builds nothing; it asserts by digest that
`:latest` is the tagged image, refuses an image that does not declare
`eu.ferroehr.image.carries-sandbox-posture=true`, deploys through
[`rubentalstra/hetzner-deploy-action`](https://github.com/rubentalstra/hetzner-deploy-action),
and then fetches `https://sandbox.ferroehr.eu/ferroehr/rest/status` FROM the
runner, requiring the served `server_version` — a bare 200 is not proof, the
deployment being replaced answers 200 too.

The box trusts three restricted keys this way: two CI keys, of which
`HOSTED_SSH_KEY` holds one, and the operator's manual reseed key. A fourth
key, the SMART on openEHR launcher's, is restricted the same way to the
launcher's own script ("The SMART on openEHR launcher", below). One
person key keeps a shell, by design, for bootstrap and recovery; the
database box trusts that key alone.

`HOSTED_SSH_KEY` and `HOSTED_KNOWN_HOSTS` are ENVIRONMENT secrets in the
`hosted` environment, so nothing else in this repository can reach the key.
No Hetzner API token exists in CI at all — the deploy talks to the host and
nothing else, so a leaked key cannot destroy the server.

## The image the box names: the release, or a v6 candidate

`deploy.sh` deploys the image the app box's `.env` names in `FERROEHR_IMAGE`
and `FERROEHR_VIEWER_IMAGE`. Normally both name the `:latest` release
pointer, so the `sandbox` leg of a release deploys that release and its
version check finds the release's `server_version`.

During the v6 candidates the box runs each candidate instead (owner decision,
2026-11-26, #6717):

1. **When a candidate is cut** (`v6.0.0-rcN`), whoever cuts it rolls it on
   in this order. A prerelease moves no `:latest`, so no release leg does
   this step.
   1. Keep a timestamped copy of the box's `.env` as the rollback
      (`cp -p .env ".env.$(date -u +%Y%m%dT%H%M%SZ)"`), then move both lines
      to that candidate's tag and index digest. `.env.prev` is no rollback
      here: the `release` verb writes it, and a later step may too (#7734).
   2. Bring the box up on the candidate by hand, through the operator's
      manual reseed key: the `wipe` verb, then the `deploy` verb. Wait for
      `/health/readiness` to answer 200 and for `/ferroehr/rest/status` to
      name the candidate in `server_version`.
   3. Install the candidate's `deploy.sh` (`sandbox-ferropix-rollout.sh
      --step 3`, run from the candidate's tag), so the box offers the
      `release` verb the next release needs. The script refuses to run while
      the box serves another release, so this comes after the bring-up.
   4. Run the full reseed (`sandbox-reseed.yml`, #6694).

   The reseed cannot be the bring-up (#7541). It reads the version the box
   serves before its wipe and requires that version back after its deploy,
   so a reseed run straight after the `.env` edit reads the old candidate,
   boots the new one, fails its verification and leaves the box wiped and
   unseeded.
2. **The release moves the lines back.** The `sandbox` leg of the v6.0.0
   release, and of every release after it, deploys with the `release` verb:
   `deploy.sh` moves both lines to the `:latest` pointer of the repository
   each names, keeps the previous file as `.env.prev`, prints the two lines
   it wrote, and then deploys. Nobody moves them by hand. A box whose
   `deploy.sh` lacks the verb fails the leg before anything is deployed, and
   names the install step above.

Read the two lines on the box with `grep -E '^FERROEHR(_VIEWER)?_IMAGE=' /opt/ferroehr-sandbox/.env`
after each candidate, and in the `sandbox` leg's log after a release.

## The SMART on openEHR launcher (launch.ferrohealth.eu)

The SMART on openEHR launcher (FerroHEALTH/SMART-on-openEHR-launcher-v2,
Apache-2.0) is a public developer sandbox for SMART on openEHR apps: it runs
its own mock authorization server and proxies an app's ITS-REST and AQL calls
to a CDR. Its public instance is `launch.ferrohealth.eu`, and its CDR is this
sandbox (#7452). The launcher uses no FerroHEALTH product in its auth flow.

### Two compose projects and two networks

The launcher runs as its own compose project, `/opt/smart-launcher`, image
`ghcr.io/ferrohealth/smart-on-openehr-launcher`, deployed by its own
restricted key and lane in the launcher repository. A launcher release never
goes through this directory's deploy, and a FerroEHR release never redeploys
the launcher.

The launcher's lane deploys over SSH as `deploy` with a key that
`cloud-init.yaml` trusts as
`restrict,command="/opt/smart-launcher/deploy.sh"` (comment
`deploy@ci-smart-launcher`): `restrict` turns off forwarding, the pty and
`~/.ssh/rc` (sshd(8), AUTHORIZED_KEYS FILE FORMAT), and the key runs that one
script whatever the client asks for. The private half is `LAUNCHER_SSH_KEY`
in the launcher repository's `hosted` environment. The script is the
launcher's own, installed by its lane in its `deploy`-owned directory;
FerroEHR only trusts the key.

The projects meet on one named network, `ferroehr-sandbox-shared`. This
compose file declares it under that fixed name and puts two services on it:
Caddy, and the development issuer that owns the CDR's network namespace,
which answers there as `ferroehr` as it does on the compose network. The
launcher's compose file declares the same network `external: true`. This
project creates the network on `up -d`, so the box's `deploy.sh`, which does
not update itself, needs no step for it; a `docker compose down` of this
project fails while the launcher is attached, and nothing in the deploy lane
runs one.

The launcher sends its Basic credential to the CDR over plain HTTP, so that
hop runs on a second network, `ferroehr-launcher-cdr`, declared `internal:
true`, which only the CDR's namespace and the launcher join. Every container
on the box joins `ferroehr-sandbox-shared`, and Docker grants containers
`NET_RAW` by default, so a neighbour there could ARP-spoof the hop and read
the password (RFC 7617 §4). The CDR runs in the development issuer's network
namespace, and compose refuses `networks` beside `network_mode`, so the issuer
joins this network for it, with the alias `ferroehr-cdr`. The launcher joins
it `external: true` and stays on `ferroehr-sandbox-shared` only so Caddy can
reach it. This project creates the network on `up -d`, like the shared one.

What the launcher project takes from this posture:

| What | Value |
|---|---|
| Networks | `ferroehr-sandbox-shared` and `ferroehr-launcher-cdr`, each declared `external: true` |
| Its container on that network | `smart-launcher`, answering on port 8080; Caddy proxies `launch.ferrohealth.eu` to `smart-launcher:8080` |
| The CDR's ITS-REST base | `http://ferroehr-cdr:8080/ferroehr/rest/openehr/v1`, on `ferroehr-launcher-cdr` only; the CDR publishes no port, and its `public_base_url` stays `https://sandbox.ferroehr.eu`, so a `Location` header names the public host |
| Memory | a limit of 512m in its compose file (the budget above) |
| The CDR login | the Basic user `ferroehr-launcher`, with its password at `/opt/smart-launcher/secrets/cdr-password`, owned by `65532:65532` with mode `0400` |
| The patients | the launch set below |

Until the launcher's container runs, `launch.ferrohealth.eu` answers 502
from Caddy with a valid certificate, and `sandbox.ferroehr.eu` is unaffected.

Both networks reach the issuer's whole namespace, `ferroehr-launcher-cdr`
included, since the CDR, the development issuer and FerroPIX share it.
Besides the CDR on 8080 the launcher can reach the development issuer on
8180, as the viewer and Caddy can on the compose network; FerroPIX runs in
the namespace but binds `127.0.0.1:8090` (`FERROPIX__SERVER__LISTEN`), so it
stays out of reach. The launcher addresses only `ferroehr-cdr:8080`. The
launcher image is the family's own and the data is synthetic and wiped
nightly, so this posture accepts that reach.

### The launcher's CDR user

`ferroehr.sandbox.toml` declares the Basic user `ferroehr-launcher`, apart
from the public demo logins, and binds it to the `PERSON` with the binding key
`ferroehr-launcher`. The `ferroehr-provision` one-shot provisions that
`PERSON` with the demo users, and `ferroehr-hold-launcher` grants it
`user/composition-*.cruds` and `user/aql-*.cruds` (EHR data, compositions,
stored and ad hoc queries) and `user/template-*.rs` (reading the templates the
launch set uses). It holds no product scope and is not `first_admin`, so the
ADMIN and DEMOGRAPHIC APIs refuse it.

Its password is not the public demo password and lives only on the box. The
CDR reads the Argon2id hash from the compose secret
`ferroehr-launcher-password-hash`, the file `.env` names:

```sh
FERROEHR_LAUNCHER_PASSWORD_HASH_FILE=./secrets/launcher-password-hash
```

Without that line `docker compose config` fails, and a line that names a
missing file stops `deploy.sh` before it installs anything, as for the
signing key. So make both files before the first deploy of a release that
carries this posture. As `deploy` in `/opt/ferroehr-sandbox`, once
`/opt/smart-launcher` exists (it is made with the launcher's lane, owned by
`deploy`), with `RUST_IMAGE` the builder pin of `docker/Dockerfile` as in
"Making the key":

```sh
install -d -m 0700 /opt/smart-launcher/secrets
docker run --rm -v "$PWD/secrets:/s" -v /opt/smart-launcher/secrets:/l "$RUST_IMAGE" sh -euc '
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq && apt-get install -y -qq --no-install-recommends argon2 >/dev/null
  umask 077
  head -c 32 /dev/urandom | base64 | tr -d "\n" > /l/cdr-password
  salt="$(head -c 16 /dev/urandom | base64 | tr -d "\n=")"
  argon2 "$salt" -id -t 2 -m 15 -p 1 -e < /l/cdr-password | tr -d "\n" > /s/launcher-password-hash
  case "$(cat /s/launcher-password-hash)" in "\$argon2id\$v=19\$m=32768,t=2,p=1\$"*) ;; *) exit 1 ;; esac
  chown 65532:65532 /s/launcher-password-hash /l/cdr-password
  chmod 0400 /s/launcher-password-hash /l/cdr-password'
```

The password is 32 random bytes in base64, never printed, and the hash sits
above the CDR's Argon2id floor (`m >= 19456`, `t >= 2`). The password file is
owned by `65532:65532`, the user the launcher image runs as, with mode
`0400`, so the launcher's container reads it and nothing else on the box
does; `deploy` has no sudo, so the lane could not change it. The `secrets`
directory stays `deploy`'s with mode `0700`, and the launcher makes its own
signing and sealing keys there as `deploy`. Then add the `.env` line above (keep a copy of the old `.env`
as `.env.prev`). To rotate, make both files again and redeploy both projects.

### The launch set

The nightly reseed creates the 24 demo EHRs at fixed ids (`ehr_id` in
`scripts/sandbox/seed/manifest.json`, through ITS-REST `PUT /ehr/{ehr_id}`),
and the walker refuses a run that finds a demo subject under another id. So
the launcher's patient picker lists the same EHRs after every wipe. Patients 9
to 24 carry the edge cases an app meets (#7502). Every name and date is
invented. The patient's `PERSON` in the demographic API carries the name, the
birth date, the sex and the patient identifier (`DEMO-0000nn`, issuer
`urn:oid:2.999.7.3`). It is written before the EHR, so no visitor sees a record
without its name while the seed runs, and the seed fails when the patient list
shows one without a name at the end. The launcher keeps its
own synthetic display data per `ehr_id` in its fixture.

| Patient | `ehr_id` | Hospital identifier (`urn:oid:2.999.1.1`) | The patient | `EHR_STATUS` at the end of the seed |
|---|---|---|---|---|
| 1 | `c89b7177-a5be-41bd-9d4f-92815ff2b310` | `sandbox-patient-01` | Isa de Vries, born 1984-03-12 | active |
| 2 | `b6833da7-6206-498f-a240-bd009ebe7a0a` | `sandbox-patient-02` | Jonas Bakker, born 1957-11-02 | active |
| 3 | `76bfd316-b226-4878-8992-ebedb523a30c` | `sandbox-patient-03` | Lotte Visser, born 1999-06-21 | active |
| 4 | `e98a9dd6-b070-47ee-a3e2-3623c5487ae5` | `sandbox-patient-04` | Milan Smit, born 1972-01-30 | active |
| 5 | `2c35cf40-1a2f-4e70-8000-9266903068bf` | `sandbox-patient-05` | Noor Mulder, born 2010-09-08 | active |
| 6 | `ae2f92cf-9c6d-40ae-997f-8945e1f2f544` | `sandbox-patient-06` | Sem de Boer, born 1946-04-17 | active |
| 7 | `a00d80bb-6181-4ead-8705-d18b6d1f2a37` | `sandbox-patient-07` | Eva Jansen, born 1988-05-14 | ends not queryable: AQL leaves it out |
| 8 | `7c3c2bae-3e73-4ac2-b6b0-400e5253869b` | `sandbox-patient-08` | Pieter Bos, born 1963-09-27 | ends not modifiable: a write is refused |
| 9 | `db0394cf-fc69-49b3-9b5b-c809c40cb000` | `sandbox-patient-09` | Baby girl Bakker, a newborn born 9 days before the run, with a newborn name and no given name | active |
| 10 | `6c9de875-fa7e-425a-91ae-33f291959c78` | `sandbox-patient-10` | Daan Mulder, an infant born 214 days before the run | active |
| 11 | `5a1da249-e9eb-4fd8-9cc4-8c3e5346315d` | `sandbox-patient-11` | Fleur Hendriks, a teenager, born 2011-06-03 | active |
| 12 | `3b060451-90c5-47f8-b208-56822a985484` | `sandbox-patient-12` | Wilhelmina Kok, born 1929-08-21 | active |
| 13 | `6923de7f-c33c-4b6c-82a0-a5456ce4ce53` | `sandbox-patient-13` | Hendrik Prins, born 1924-02-11 | active |
| 14 | `8594199e-84b1-49fa-8332-495fcb01acbb` | `sandbox-patient-14` | Lucas de Wit, born 1996-02-29 | active |
| 15 | `30b3e81a-a2aa-4a75-8cbb-7cd4ffdc627e` | `sandbox-patient-15` | Anne-Marie van Dijk-Smit, a hyphenated given and family name | active |
| 16 | `5a47dd01-e12e-482a-b85c-bac7eea74c28` | `sandbox-patient-16` | Łukasz Dvořák, a name with diacritics | active |
| 17 | `8450b281-55ea-40df-8480-ca15bf58aa27` | `sandbox-patient-17` | Johannes Petrus Visser, two given names | active |
| 18 | `23218589-4c63-4c8d-a0d7-2a169d8f915d` | `sandbox-patient-18` | Ingrid Vermeulen-Bos, a legal name and the maiden name Ingrid Bos, each its own name in `identities` | active |
| 19 | `c2e08020-daf6-4c58-91d4-dc6d7711ae0f` | `sandbox-patient-19` | Alexandrina Wilhelmina Cornelia Theodora van Oldenbarnevelt-Rijnsburger tot Westerveld en Zuylenstein | active |
| 20 | `4de5eb7b-c820-4c77-92a0-d263bb12453a` | `sandbox-patient-20` | Thijs Jacobs, no patient identifier on the `PERSON` | active |
| 21 | `9be7ca0d-f722-4952-b4a9-9ed4e3bb467c` | `sandbox-patient-21` | Gerrit Willems, died 2026-11-27 aged 78 | active: the EHR still takes writes |
| 22 | `82f031e7-089e-4d12-aecc-24eec0bd66b9` | `sandbox-patient-22` | Cornelia Dekker, died 2009-03-15 aged 77 | ends not modifiable: closed after the death |
| 23 | `abf59e1d-1a7c-4f8b-baaf-9e578dac6777` | `sandbox-patient-23` | Sanne Kuipers, born 2025-01-10, died 2025-03-28 aged 2 months | active |
| 24 | `5fc5f732-8441-42e4-aaf3-3a4001a6a037` | `sandbox-patient-24` | Robin Smit, born 2013-04-18, no recorded sex | active |

Each `EHR_STATUS` names its patient by the pseudonym FerroPIX minted for the
hospital identifier in `urn:oid:2.999.7.1` (the patients and FerroPIX,
below). FerroPIX's database is never wiped, so the subject of each EHR is the
same every night too. Every EHR takes writes except 8 and 22; 7 and 8 show
the two status flags. Every EHR holds the `episodes` folder of its directory,
which the launcher's episode picker reads, and the vital signs, the problem
list, the medication list and the allergies (in the International Patient
Summary).

The birth dates of patients 9 and 10 count back from the day of the run, so
the newborn stays under a month old and the infant under a year. The RM
records no death on `EHR_STATUS` or on `PERSON` (demographic IM, section
2.2.10), so each death of patients 21 to 23 is a composition of FerroEHR's
demo death template: a death summary with the date and time, the place and
the age at death (`openEHR-EHR-EVALUATION.death_summary.v1`), and the cause of
death in free text (`openEHR-EHR-EVALUATION.cause_of_death.v1`). No CKM
template carries the death summary's own age at death, so
`tools/seed-templates` writes this one from the vendored CKM archetypes
(`scripts/sandbox/seed/templates/`). Patient 22 died long ago, so its EHR ends
not modifiable, a deactivation RM EHR IM 1.1.0 section 4.5 ("EHR Active
Status") names for a patient who has died. Patient 21 died recently and its
EHR still takes writes.

The operational templates their compositions use, all loaded by the seed:

| Template id | Patients |
|---|---|
| `Vital signs` (ADL 1.4) | all |
| `Problem/Diagnosis list item R1` (ADL 1.4) | all |
| `cnf.tpl.dv_coded_text_binding_sct` (ADL 1.4) | 1 |
| `Medicines list item R1` (ADL 1.4) | all |
| `Generic lab test result example simple` (ADL 1.4) | 1 to 8 |
| `International Patient Summary` (ADL 1.4) | all |
| `ePrescription (FHIR)` (ADL 1.4) | 1, 2, 3, 4, 5, 6 |
| `GP data set` (ADL 1.4) | 1, 2, 3, 4, 5, 6 |
| `eReferral` (ADL 1.4) | 1, 2, 3, 4, 5, 6 |
| `CCTA report` (ADL 1.4) | 1, 3, 5, 7 |
| `British Columbia Cancer agency Breast Cancer Synoptic Report` (ADL 1.4) | 2, 4, 6, 8 |
| `TREAT Registry report` (ADL 1.4) | 1, 4, 5, 8 |
| `openEHR confirmed COVID-19 infection report.v0` (ADL 1.4) | 1, 2, 5, 6 |
| `SARS event notification` (ADL 1.4) | 3, 4, 7, 8 |
| `Diphtheria case investigation form` (ADL 1.4) | 2, 6 |
| `Accidental poisoning case investigation form` (ADL 1.4) | 3, 7 |
| `Congenital syphilis case investigation form` (ADL 1.4) | 4, 8 |
| `FerroEHR demo death record` (ADL 1.4) | 21, 22, 23 (the deaths) |
| `minimal_evaluation.en.v1` (ADL 1.4; patients 2 to 4 also by Simplified Flat) | 1, 2, 3, 4 |
| `openEHR-EHR-COMPOSITION.cnf_vitals.v1.0.0` (ADL 2) | 1 to 8 |
| `openEHR-EHR-COMPOSITION.cnf_adl2_flat_a.v1.0.0` (ADL 2) | 1, 2 |
| `openEHR-EHR-COMPOSITION.cnf_adl2_flat_b.v1.0.0` (ADL 2) | 3, 4 |

## The demo dataset

`scripts/sandbox/reseed.sh` fills the wiped sandbox, driving only the public
REST API: the seed is the same surface a visitor uses, so a green seed run is
itself evidence that the deployment serves what it claims. The script is a
walker over `scripts/sandbox/seed/manifest.json`, and the bodies live as files
beside it, so **adding content is editing data**: a template slug, an EHR
subject, an AQL file, a party. The walker itself never changes.

The reseed seeds the release the sandbox runs, with that release's scripts
(#4370). Its first job, `served`, reads `solution_version` from the ITS-REST
system `OPTIONS /ferroehr/rest/openehr/v1` before anything is wiped, and both
the `identities` and the `seed` job check out the tag `v<version>`, so the routes the walker calls,
the corpus it loads and the manifest's pins are the deployed version's. A
change to the walker or the dataset on `main` reaches the sandbox with the
next release, and a version with no tag fails the run by name.

That rule paused the nightly reseed between 5.6.3 and 5.7.0 (#5052). The
v5.6.3 tag carried a walker that expected `422` for a refused library
archetype and seeded the directory without `archetype_details`, so a run
against it wiped the sandbox and stopped at the first refused archetype. The
schedule was disabled on 2026-11-05, the sandbox was seeded by hand from
`main` meanwhile, and the schedule ran again from 2026-11-11, once v5.7.0,
whose tag carries both fixes, was deployed.

### The demo PERSON

The demo login `ferroehr` is a Basic user, and a Basic user is a person: it
binds the `PERSON` that carries its binding key `ferroehr` under
`urn:example:basic-user` (`[[authz.party_binding.basic_user]]`), and every
request is refused `refused-unbound` while none does. The nightly wipe deletes
every `PERSON`, so the compose file's `ferroehr-provision` one-shot provisions
it again the way an identity provider provisions people: as the
`sandbox-scim` client, which the `ferroehr-grant` service grants
`scim_provision` in the CDR first (`ferroehr party-binding grant`), with a
client credentials token for the scope `ferroehr/scim` from the development
issuer, it creates the User at `/scim/v2/Users` (RFC 7644 §3.3) and exits.
The box's `deploy.sh` runs it once with every `docker compose up -d`, on a
deploy and on the nightly reset, which brings the CDR up through `deploy`. A
`409 uniqueness` for a User this client finds by `userName` counts as
provisioned already, and any other answer fails the run, so nothing polls the
SCIM endpoint between deploys. FerroEHR creates the `PERSON` and its
professional `ROLE` and issues the `PERSON`'s id, so no party id is fixed
anywhere, and no Basic machine user or administrator role seeds it. A Basic
user is a credential alone, so the `ferroehr-hold` service then grants that
`PERSON` the SMART on openEHR scopes of every resource family
(`ferroehr party-binding grant --basic-user ferroehr --operation hold_scopes`)
once the one-shot has succeeded; the demo user holds ADMIN and the
product scope as `[authz.rbac] first_admin`.
`reseed.sh` waits for the login to bind and hold its scopes before it commits anything, so every
seeded version names the demo `PERSON`, and it reads the first
EHR's `EHR_STATUS` version back to check that its committer references a `PERSON`.

### The patients and FerroPIX

The CDR resolves patients through FerroPIX (`[record] subject_index = "pixm"`),
so every `EHR_STATUS` names its patient by a pseudonym in the clinical domain
`urn:oid:2.999.7.1` (`[privacy] subject_namespaces`). The manifest's subjects
(`sandbox-patient-01` and on) are the patients' identifiers in
the synthetic hospital domain `urn:oid:2.999.1.1`. Before the seed, the
reseed's `identities` job pipes them over SSH into the deploy script's
`identities` verb, which runs the compose file's `ferropix-seed` one-shot:
each subject is fed to FerroPIX as the Patient Identity Source
`sandbox-source` (ITI-104, an idempotent conditional update), and asked for
as the CDR's client `ferroehr` (ITI-83), which mints its pseudonym on the
first ask and answers the same one after. The answer is the file
`reseed.sh` reads as `SANDBOX_IDENTITIES`. FerroPIX's database is never wiped,
so every night answers the same pseudonyms, and after a reset the CDR's EHRs
and FerroPIX's identities agree. The `identities` job refuses an answer whose namespace
the served release's `[privacy] subject_namespaces` does not declare, or whose
pseudonyms are not UUIDs, before the seed sends anything, and the
`hosted-deploy-script` guard runs the verb on a stand-in box and holds every
`EHR_STATUS` body `reseed.sh --render-ehrs` writes to the same list (#5409).
The verb always runs the one-shot: it reads no CDR configuration key, since
the copy on the box never sees a release rename one. A visitor sees the resolution through
`POST /ferroehr/rest/extensions/v1/query/cohort` with `subjects` named in
`urn:oid:2.999.1.1` (`[privacy.cohort] subjects = true`; the small-cell floor of 5
applies).

FerroPIX and the CDR accept a plain-`http` token issuer only on loopback
(RFC 8414 §2), so the development issuer (NAV's `mock-oauth2-server`, which
signs any client credentials request) owns one network namespace that the
CDR, FerroPIX and the seed join, as in the compose quickstart. The issuer
publishes no port and FerroPIX binds `127.0.0.1:8090`, so nothing outside the
box reaches either. A namespace owner with members cannot be replaced, so
`deploy.sh` removes the CDR and FerroPIX containers before its `up -d`.

One run loads, in about 590 requests:

| What | How much |
|---|---|
| ADL 1.4 operational templates | 17 (the curated CKM pack, `corpus/templates/ckm/`, plus one terminology-binding template) |
| ADL 2 archetypes | 234: 231 from the vendored 2013 CKM corpus plus 3 of our own |
| ADL 2 templates | 5 (4 of our own plus one carried by the corpus); two of ours are SOURCE templates the CDR flattens against that archetype library |
| EHRs | 8, each with a distinct subject and a mixed record |
| Compositions | 183 (167 ADL 1.4, 16 from CDR-generated ADL 2 examples) |
| Further versions | 6 COMPOSITION, 2 EHR_STATUS |
| Demographic parties | 6 persons, 3 roles, 2 party relationships |
| Directories | one FOLDER tree per EHR, its items real composition references |
| Stored AQL queries | 5, under the `eu.ferroehr.sandbox` namespace |

The ADL 2 archetype step offers the whole 322-file corpus, parents before
children, and pins both outcomes in the manifest: 231 artefacts stored, 91
refused with a `422`. 88 refusals are AOM2 validity findings on the 2013
conversions: constraints on an attribute the RM does not declare
(`DV_QUANTITY.property`), languages, slots and node ids that do not conform
to the flat parent, and eight children of refused parents that therefore have
no flat parent to validate against, and the one template whose filler
(`apgar`) the upload order reaches only after it, so no stored archetype
fills it (VARXR). Every
refused file is adjudicated by name in the corpus gate (`crates/openehr-adl/tests/it/ckm_archetype_packs.rs`), and
a change in either count fails the run instead of passing quietly.

The other three refusals need the LOINC index FerroTERM serves on the box:
`apgar` binds the LOINC answer codes `LA6713` to `LA6727` without their check
digit and `braden_scale` binds the mistyped `LA9605-4` (both VETDF), and
`braden_scale-child` then has no stored parent (VASID). A terminology server
that serves no LOINC cannot verify the bindings, so the CDR warns and stores
all three (AOM2 VETDF: "subject to tool accessibility"), and the library loads
234 / 88. The seed asks the CDR for a LOINC code before the library step and
stops with that diagnosis when the posture serves none (#4278). A local run
without LOINC sets `SANDBOX_TERMINOLOGY=without-loinc` and expects 234 / 88.

Three of the 24 EHRs end the run with
a second `EHR_STATUS` version: one not queryable and two not modifiable, one
of them after the patient's death, so both flags are visible on live data.

Measured on 2026-09-02 against the composed quickstart stack on an 8-CPU/8 GB
Docker VM: **39–45 s** from an empty schema, under a second on a repeat run.
The data is ~9 MB of canonical composition JSON and leaves a **24 MB**
database. Against the box, the ~590 sequential HTTPS round trips dominate the
wall clock, and the `seed` job's `timeout-minutes: 20` covers that with room
for the 12 × 15 s retry budget.

Repeats are safe. The definition surfaces answer `409` when the artefact is
already there and the walker accepts that; the EHRs resolve by subject before
being created; and a marker query (`eu.ferroehr.sandbox::seeded_records`) stored last
records completion, so a second run reports "already seeded" and touches nothing.

The terminology seed under `docker/terminology/seed/` belongs to the
conformance lane and stays out of this deployment. Its two synthetic code
systems live under `cnf.example.test`, and no example in the CKM pack
references them; the coded text those examples do carry (`openehr`, ISO 639-1,
ISO 3166-1, plus external SNOMED CT references) resolves against the server's
own in-process terminology bundle.

## The signing key

The sandbox signs every version with an ML-DSA-65+Ed25519 key of its own
(RFC 9980 algorithm ID 30), `[record.signing] mode = "pgp"` in
`ferroehr.sandbox.toml`, and seals the access log into signed checkpoints
with it. The key is made on the app box and never leaves it: no copy goes
into the repository, the image, CI, a log or a message.

The key and its passphrase are two files under
`/opt/ferroehr-sandbox/secrets/`, a directory only `deploy` may enter. Both
are owned by 65532, the user the CDR image runs as, with mode `0400`, so
neither `deploy` nor any other account but root reads them. The compose
file mounts them into the CDR as the secrets `ferroehr-signing-key` and
`ferroehr-signing-passphrase` (at `/run/secrets/<name>`, the paths the
configuration names), and the passphrase alone into the `ferroehr-grant`,
`ferroehr-hold` and `ferroehr-hold-clinician` one-shots, whose configuration
loader reads it. `.env`
names the two files:

```sh
FERROEHR_SIGNING_KEY_FILE=./secrets/signing-key.asc
FERROEHR_SIGNING_PASSPHRASE_FILE=./secrets/signing-passphrase
```

`deploy.sh` refuses to start the CDR without them, before it installs
anything or stops the running CDR: without either line `docker compose
config` fails, and a line that names a file missing from the box stops the
deploy with the file named. Its copy on the box takes that second check
only when it is installed by hand from `cloud-init.yaml` (see Bootstrap and
recovery).

### Making the key

GnuPG cannot make an ML-DSA-65+Ed25519 key. `ferrohealth-sop`, the Stateless
OpenPGP command line of `ferrohealth-openpgp-pq` at the version
`docs/VERSIONS.md` pins, can. The box carries no Rust toolchain, so it is
built in the Rust image `docker/Dockerfile` builds the server with, and the
key is made in that image with no network. As `deploy` in
`/opt/ferroehr-sandbox`:

```sh
RUST_IMAGE=rust:<version>-slim-trixie@sha256:<digest>   # the builder pin of docker/Dockerfile
install -d -m 0700 secrets tools
docker run --rm -v "$PWD/tools:/out" "$RUST_IMAGE" \
  cargo install ferrohealth-openpgp-pq --version =0.1.0 --locked --root /out/sop
docker run --rm --network none -v "$PWD/tools/sop:/sop:ro" -v "$PWD/secrets:/s" \
  "$RUST_IMAGE" sh -euc '
    umask 077
    head -c 32 /dev/urandom | base64 | tr -d "\n" > /s/signing-passphrase
    /sop/bin/ferrohealth-sop generate-key --signing-only \
      --with-key-password=/s/signing-passphrase \
      "FerroEHR hosted sandbox <sandbox@ferroehr.eu>" > /s/signing-key.asc
    /sop/bin/ferrohealth-sop extract-cert < /s/signing-key.asc > /s/signing-cert.asc
    echo probe | /sop/bin/ferrohealth-sop sign \
      --with-key-password=/s/signing-passphrase /s/signing-key.asc > /tmp/probe.sig
    echo probe | /sop/bin/ferrohealth-sop verify /tmp/probe.sig /s/signing-cert.asc > /dev/null
    chown 65532:65532 /s/signing-key.asc /s/signing-passphrase
    chmod 0400 /s/signing-key.asc /s/signing-passphrase
    chmod 0444 /s/signing-cert.asc'
sha256sum secrets/signing-cert.asc | cut -c1-12
```

The passphrase is 32 random bytes in base64, written without a line ending
and never printed. The probe signs and verifies one line with the new pair
before anything uses it. `signing-cert.asc` is the public half: the only
file of the three that may be shown, and the log names its 12-digit SHA-256
fingerprint. Then add the two `.env` lines above (keep a copy of the old
`.env` as `.env.prev`).

### Rotating the key

Make the new pair beside the old one under `.new` names with the same two
containers, move the old three files to `secrets/retired-<date>/`, move the
new ones into place, and run the reseed at once (`sandbox-reseed.yml` by
`workflow_dispatch`): its wipe empties the store and its `deploy` recreates
the CDR on the new key. Until then a CDR that restarts reads the new key and
refuses what the old one signed. The wiped store holds no version the old
key signed, so the configuration lists no `retired_key_files`. A rotation without a wipe (a key taken out of service
mid-day) lists the old certificate's public half there, in the posture, in
the same release. Delete a retired directory only once nothing it signed
is kept anywhere.

## Bootstrap and recovery

The first posture on a fresh box (or recovery from a broken one) is manual by
design: copy this directory's five posture files (`docker-compose.yml`,
`Caddyfile`, `ferroehr.sandbox.toml`, `ferroehr-viewer.sandbox.toml`,
`ferropix.sandbox.toml`) plus a filled-in `.env` to
`/opt/ferroehr-sandbox/` and run `docker compose up -d` as the `deploy` user.
From the next release on, `deploy.sh` keeps them current from the image, and
each replaced file leaves a `.prev` copy beside it for rollback.
`deploy.sh` itself does not self-update: a new version reaches the box by
hand, or by rebuilding the box from `cloud-init.yaml`.

## Rebuilding the terminology index

FerroTERM refuses an index built for another artifact layout, so a pin bump
that moves the layout needs a rebuilt index on the box before the release's
`sandbox` leg runs; the `ferroterm-index-layout` CI job fails the pull request
until `ferroterm-index.env` says so. Build both indexes off-box with the
`ferroterm-build` that the pinned image ships, from the licensed releases:

```sh
IMG=ghcr.io/ferrohealth/ferroterm:<version>@sha256:<digest>
docker run --rm --user "$(id -u):$(id -g)" -v <snomed-dir>:/in:ro -v <out>:/out \
  --entrypoint /usr/local/bin/ferroterm-build "$IMG" \
  --rf2 /in/SnomedCT_InternationalRF2_PRODUCTION_<date>.zip --out /out/int
docker run --rm --user "$(id -u):$(id -g)" -v <loinc-dir>:/in:ro -v <out>:/out \
  --entrypoint /usr/local/bin/ferroterm-build "$IMG" \
  --loinc /in/Loinc_<version>.zip --out /out/loinc
```

Copy `<out>` to `/opt/ferroehr-sandbox/ferroterm-index.new/`, check that both
`manifest.json` files carry the expected `storeLayout`, swap the directory for
`ferroterm-index` (keeping the old one until the new one serves), set
`FERROTERM_IMAGE` in `.env` when the box must run ahead of the image's
posture, and run `docker compose up -d ferroterm`. The release archives never
reach the box. Step 4 of the rollout script below checks the layout and, given
`SNOMED_RF2_ZIP` and `LOINC_ZIP` on the operator's machine, runs exactly these
steps.

FerroTERM 0.3 reads its configuration tree only: the compose file sets
`FERROTERM__TERMINOLOGY__CODE_SYSTEMS` and `FERROTERM__TERMINOLOGY__INDEX`,
and the index list in `.env` is `FERROTERM_INDEXES`, comma-separated, where
FerroTERM 0.1 read `FERROTERM_INDEX`, colon-separated. FerroTERM 0.3.3, 0.4.0, 0.4.1 and 0.4.5 read
artifact layout 7, the layout of the index the box carries (built with
`ferroterm-build` 0.1.6, `ferroterm-index.env`), so the move from 0.1.6 needs
no rebuild.

## Rolling out FerroPIX (#4242)

`sandbox-ferropix-rollout.sh` carries every hand step on both boxes. Run it
from a checkout of the tag the sandbox serves on your own machine (it refuses
any other checkout and names the tag); it reaches the boxes over SSH as
`deploy` (`APP_HOST`, default `167.233.172.220`; `DB_HOST`, default
`postgres.ferroehr.eu`; `SSH_USER`). Every step prints `==> step N:` and then
`OK:`, `SKIP:` or `FAIL:` with its evidence, a re-run is safe, and `--check`
verifies without changing anything; with no `--step` it runs steps 1 to 6.
No secret is printed: the log shows a 12-digit SHA-256 fingerprint.

1. **Preflight.** Both boxes answer over SSH, and the log lists what runs on
   each (image, version, health).
2. **DB box.** Creates the `ferropix` role (no superuser) and database,
   revokes `PUBLIC`'s grants on it, and grants the role `CONNECT`, `CREATE`
   and `TEMPORARY`. The password is generated on the box (or read from
   `FERROPIX_DB_PASSWORD`) and kept in `/opt/ferroehr-postgres/.env` as
   `FERROPIX_DB_PASSWORD`. It checks that PostgreSQL is published on the
   private address alone, then logs in as `ferropix` from the app box over
   the private network.
3. **App box.** Writes `FERROPIX_DATABASE_URL`, `FERROPIX_DATA_KEY`
   (generated on the box) and `FERROTERM_INDEXES` (the old `FERROTERM_INDEX`
   with commas) into `.env`, keeping the file before it as
   `.env.rollout-<UTC timestamp>` and leaving `.env.prev` alone. The URL ends
   in `?sslmode=verify-full&sslrootcert=/etc/ferroehr-db-ca/ca.crt` (#7115);
   a line that already names the database with `sslmode=verify-full` stays as
   it is, and the step, `--check` included, fails on a URL short of
   `verify-full` with `sslrootcert`, which the production profile refuses at
   boot (#7734). Per the lesson above, a line
   stays commented out until the running release knows it, unless no
   container of the installed posture receives the name. These three are
   compose substitution names that no container receives, so they are written
   active: the v5.5.0 deploy refuses a posture whose FerroPIX names are unset,
   and would otherwise never install. It comments out a `FERROTERM_IMAGE`
   line that names another FerroTERM than the compose file pins: the box
   carried FerroTERM 0.1.6 that way, which reads none of the 0.3 settings,
   so it served no index and no LOINC (#4278). A `FERROPIX_IMAGE` line that
   names another FerroPIX than the compose file pins is commented out the
   same way, since `ferropix.sandbox.toml` is written for the pinned release
   (#4392). It also installs this checkout's
   `deploy.sh`, which carries the `identities` verb the nightly reseed calls
   from the moment this change merges.
4. **The FerroTERM index.** Compares each index's `storeLayout` on the box
   with `ferroterm-index.env`; layout 7 on both means no rebuild.
5. **After the v5.5.0 deploy** (a `SKIP:` before it). Recreates the stack
   (`docker compose pull`, then the CDR and FerroPIX removed and `up -d`,
   never `restart`), or installs the posture with the `deploy` verb if the
   release's deploy did not. It waits for every container to report healthy,
   checks that FerroTERM and FerroPIX run the pinned versions (FerroPIX
   0.0.12 since #4392) and that the CDR resolves the
   manifest's LOINC probe code, registers the demo patients through the
   `identities` verb, and, unless the demo data is already seeded under the
   pseudonyms, wipes and restarts the CDR before it reseeds (a definition an
   unfinished seed stored answers `409` and would count as stored). It then
   verifies end to end: a cohort named by the hospital identifiers
   resolves through FerroPIX to the EHRs carrying FerroPIX's pseudonyms,
   FerroTERM answers through the CDR's `/terminology` route, and the public
   URL serves the CDR and the viewer.
6. **The database box onto the pinned image** (#4252). Reads the running
   image, `server_version` and the data volume, and stops when the box
   already runs the pin. Otherwise it pulls the pin and refuses when its
   `PG_MAJOR` differs from the running major (a major upgrade needs
   `pg_upgrade`, which this step never runs). It then sets
   `FERROEHR_POSTGRES_IMAGE` in `/opt/ferroehr-postgres/.env` and points the
   compose image line at it, keeping `.env.prev` and
   `docker-compose.yml.prev`, and recreates PostgreSQL with
   `docker compose pull` and `docker compose up -d`, never `restart`. The
   sandbox is unavailable for about a minute. It waits for PostgreSQL to
   report healthy, checks that the container kept its data volume and its
   major, that the CDR answers `/health/readiness`, and that `ferropix` logs
   in from the app box over the private network.

Run steps 1 to 4 when this change merges, before the v5.5.0 release, and the
whole script again after the release's `sandbox` job.
Step 6 runs whenever the pin moves, and it is the one step that interrupts
the sandbox.

## Moving the database box to a new major

A new PostgreSQL major is a fresh database box, never an upgrade: nothing on
it is production data, FerroPIX refuses a server older than its floor and
offers no upgrade path, and the sandbox reseeds from scratch anyway. The
compose volume carries the major in its name (`pgdata19`), so the new server
starts on an empty volume and the previous one stays for rollback. The move to
PostgreSQL 19 on 2026-11-22 (#6301) ran these steps, as `deploy` on both boxes:

1. On the app box, stop the database clients:
   `docker compose stop ferroehr ferropix viewer ferroehr-provision`.
2. On the DB box, keep `docker-compose.yml` and `.env` as `*.pg18`, then
   `docker compose stop postgres` and `docker compose rm -f postgres`. The old
   volume (`ferroehr-postgres_pgdata`) is left alone.
3. Install the compose file from `cloud-init-postgres.yaml`, keep the three
   passwords in `.env` (so the app box's connection strings do not change),
   set `FERROEHR_POSTGRES_IMAGE` there when the default does not yet name the
   new major, and run `docker compose pull` and `docker compose up -d`. The
   image's init script creates the `ferroehr` role, database and schemas.
4. Create the `ferropix` role with the stored `FERROPIX_DB_PASSWORD`, its
   database, `REVOKE ALL ON DATABASE ferropix FROM PUBLIC` and
   `GRANT CONNECT, CREATE, TEMPORARY ON DATABASE ferropix TO ferropix`, as
   step 2 of the rollout script does. A CDR release whose grant files name a
   role the new image no longer creates needs that role first (5.7.1-rc1
   needed `ferroehr_linkage`).
5. On the app box, `docker compose rm --stop --force ferroehr ferropix` and
   `docker compose up -d --remove-orphans`. The CDR and FerroPIX migrate their
   empty databases at boot.
6. Register the demo patients with the `identities` verb and run
   `scripts/sandbox/reseed.sh` from the tag the sandbox serves, as step 5 of
   the rollout script does.

To go back, stop the CDR and FerroPIX, run `docker compose down` on the DB box
(volumes stay), restore the `*.pg18` files, run `docker compose up -d`, and
start the app stack again. The old volume is deleted once the new box has
served for a while and nobody needs the rollback.

### A fresh database within the same major

A release with no upgrade path starts on empty databases even when the
PostgreSQL major stays the same: v6.0.0 has one baseline migration set per
domain and refuses the history 5.x wrote. The compose file names the volume
`pgdata19` either way, so the old data is kept as a copy under a new name.
Docker cannot rename a volume. The move to 6.0.0-rc3 on 2026-11-30 (#6694)
ran these steps, as `deploy` on both boxes:

1. On the app box, keep `.env` and the five posture files, then
   `docker compose stop ferroehr ferropix viewer ferroehr-provision`.
2. On the DB box, keep `.env` and `docker-compose.yml`, then
   `docker compose stop postgres` and `docker compose rm -f postgres`.
3. Copy the volume into `ferroehr-postgres_pgdata19-5x-<date>` with
   `cp -a` in a throwaway container, compare the two trees with `diff -r`,
   and only then `docker volume rm ferroehr-postgres_pgdata19`.
4. Set `FERROEHR_POSTGRES_IMAGE` to the release's image by tag and index
   digest, run `docker compose pull` and `docker compose up -d`, and create
   the `ferropix` role and database as step 2 of the rollout script does.
5. On the app box, copy `ferroehr-sandbox_ferropix_state` the same way and
   remove it, so FerroPIX starts on empty state beside its empty database.
6. Point both image lines in the app box's `.env` at the release, and its
   `FERROEHR_POSTGRES_IMAGE` line at the database box's new image, run the
   `deploy` verb, check `/health/readiness`, and run `sandbox-reseed.yml`.

To go back, copy each kept volume back under its original name, restore the
kept `.env` files and run the `deploy` verb. Remove the copies once nobody
needs the rollback.

## How it is watched

Four layers, each answering a different question: the containers' own
healthchecks plus `restart: unless-stopped`; the deploy's own verification;
`.github/workflows/hosted-watch.yml` every fifteen minutes (up, the served
version against the release pointer, and the viewer's landing markup — one
reused issue, closed on recovery); and size-capped log rotation, because a
box that fills its disk fails in a way that looks like nothing at all.

## What the box keeps, and what it never holds

Nothing durable and nothing secret beyond the one `.env`: the containers are
rebuilt from published images, the data is wiped nightly by design
(`sandbox-reseed.yml` — the wipe runs ON this box through the deploy
script's `wipe` verb, over the private network), and no signing key, token
or credential beyond the two database DSNs and FerroPIX's sealing key exists
on the host. FerroPIX's database is the one store the nightly wipe leaves
alone: its patients and their pseudonyms are what the reseed writes into the
CDR, so they stay. **No backups**, deliberately.

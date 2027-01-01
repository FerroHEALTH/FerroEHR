# CLI & production checklist

The binary's command-line surface, what a zero-configuration boot actually
gives you, the minimum a production deployment sets, and which material belongs
in a mounted file rather than an environment variable. Precedence, the
environment-name grammar, and file discovery are on the
[Configuration reference](configuration.md) index.

<!-- toc -->

## The command line

Every command with every option, as `--help` prints it, is on the generated
[Command-line reference](../reference/cli.md). This section explains them.

Two flags are global: they apply to the server and to every subcommand:

| Flag | Description |
|---|---|
| `--config <path>` | The configuration file to load, overriding `FERROEHR_CONFIG`. Fatal if missing or unreadable. |
| `--set <key>=<value>` | A dotted-path override, repeatable, highest precedence of all layers (e.g. `--set database.connection_budget=60`). |

With no subcommand, or with `serve`, the binary boots the server. `ferroehr --version` prints
the version and the manufacturer of the release:

```text
ferroehr <version>
Manufactured by Cadasto B.V., Comeniusstraat 2d, 1817 MS Alkmaar, The Netherlands, info@cadasto.com
https://www.cadasto.com/contact/
```

### Exit status

Every command, the server included, exits with one of these statuses, the
failure written to stderr with its whole cause:

| Status | Meaning |
|---|---|
| `0` | The command did what it was asked. |
| `1` | The command failed for any other reason: a database it cannot reach, a probe that reads unhealthy, a server that cannot serve. |
| `2` | clap could not parse the command line. |
| `75` | A schema migration could not have its lock within five minutes, because a transaction of another session holds the table (`EX_TEMPFAIL`). Nothing of it is applied. End that transaction, or start again later. Also when another session prepared the schema of the same database for 30 minutes: the message names its process id. |
| `78` | The binary refuses its configuration (`EX_CONFIG` of `sysexits(3)`): an unknown or invalid key, a semantic rule the configuration breaks, an `[auth]` table with no mechanism, a SCIM mapping it cannot serve, or a database address whose connections do not keep their session settings. |

An orchestrator can tell a configuration to fix from a failure to retry by the
status alone.

### Where the binary runs

Every command on this page is the same binary, `/usr/local/bin/ferroehr`,
and the published image's entrypoint. The image is distroless and has no
shell, so you run a command by naming the binary or by passing the
subcommand to the entrypoint, never through `sh -c`. A command runs in one
of three places.

**The binary on a host:**

```sh
ferroehr config check --config /etc/ferroehr/ferroehr.toml
ferroehr party-binding check --admin <ADMIN_PARTY_ID>
```

**The image under Docker or Docker Compose.** `config check` touches no
database, so you can check a file before an upgrade with the new image
alone, mounting the file where `FERROEHR_CONFIG` names it:

```sh
docker run --rm   -v "$PWD/ferroehr.toml:/etc/ferroehr/ferroehr.toml:ro"   -e FERROEHR_CONFIG=/etc/ferroehr/ferroehr.toml   ghcr.io/ferrohealth/ferroehr:<version> config check
```

This form sees only the file and the variables you pass. To check the
configuration a Compose service actually gets (its file, its
`FERROEHR__` environment and its secrets), run the subcommand in a
one-off container of that service. It works while the server refuses to
start, because `--no-deps` starts nothing else:

```sh
docker compose run --rm --no-deps ferroehr config check
```

The commands that read the database run inside the running server's
container:

```sh
docker compose exec ferroehr /usr/local/bin/ferroehr party-binding check --admin <ADMIN_PARTY_ID>
docker compose exec ferroehr /usr/local/bin/ferroehr party-binding adopt --admin <ADMIN_PARTY_ID> <PARTY_ID>...
```

**The Helm chart.** The server container is `ferroehr` in the Deployment
`<release>-ferroehr`, and `kubectl exec` runs a command in it with the
pod's configuration, environment and secrets:

```sh
kubectl exec deploy/<release>-ferroehr -c ferroehr -- /usr/local/bin/ferroehr config check
kubectl exec deploy/<release>-ferroehr -c ferroehr -- /usr/local/bin/ferroehr party-binding check --admin <ADMIN_PARTY_ID>
kubectl exec deploy/<release>-ferroehr -c ferroehr -- /usr/local/bin/ferroehr party-binding adopt --admin <ADMIN_PARTY_ID> <PARTY_ID>...
```

The chart mounts the configuration from its ConfigMap, so after a
`helm upgrade` an existing pod reads the new file as soon as the kubelet
syncs it, before any pod restarts. A configuration the server refuses
leaves the new pod failing in its `definitions` init container, which
runs `definitions load` and refuses first. `kubectl logs <pod> -c
definitions` shows the refusal. To run `config check` on that pod's
configuration, copy the pod into a one-off pod with no init container that
runs the check once:

```sh
kubectl get pod <failing-pod> -o json \
  | jq '{apiVersion, kind, metadata: {name: "<release>-ferroehr-config-check"},
         spec: (.spec | del(.initContainers, .nodeName) | .restartPolicy = "Never"
           | .containers |= map(select(.name == "ferroehr") | .args = ["config", "check"]
               | del(.livenessProbe, .readinessProbe, .startupProbe)))}' \
  | kubectl create -f -
kubectl logs <release>-ferroehr-config-check
kubectl delete pod <release>-ferroehr-config-check
```

The pod ends `Failed` with exit status `78` when the configuration is
refused and `Succeeded` with `0` when it is valid.

A file argument, such as `party-binding check --expected`, names a path
inside the container.

### `ferroehr config …`

```text
ferroehr config check [--config P]  # validate file + environment + --set
```

The starting point for a real `ferroehr.toml` is
[`app/ferroehr/assets/ferroehr.default.toml`](https://github.com/FerroHEALTH/FerroEHR/blob/main/app/ferroehr/assets/ferroehr.default.toml),
every key under its description with its default, generated from the
configuration types. [Every configuration key](config-keys.md) shows it whole.

`config check` runs the same validation the server runs at boot (the strict
unknown-key sweep, the type pass, the aggregated semantic rules, and the
"authentication enabled needs a mechanism" rule) and **touches no database**,
so it is safe in CI and before a rollout. It exits 0 when the configuration is
valid and 78 otherwise; on success it prints the effective configuration as TOML
with every secret redacted, and notes on stderr when `database.url` is still the
built-in development default. [Where the binary runs](#where-the-binary-runs)
shows it under Docker Compose and Helm, including for a configuration the
server refuses.

### `ferroehr db …`

```text
ferroehr db migrate   # apply the embedded migrations and exit
ferroehr db verify    # verify, issuing no DDL, that the schema matches this build
```

These exist so a least-privilege deployment can separate the two database
identities: run `db migrate` once under a DSN that holds DDL rights (a
Kubernetes Job, an init container, a CI/CD stage), then boot the server with
[`database.migrations = "verify"`](config-server.md#database) under a DSN with no DDL rights at
all. `verify` still reads all five `_sqlx_migrations` bookkeeping tables, which
no least-privilege role can do, so point `[database] migrate_url` at the credential
that prepares the schema. See
[Operations](../database-operations.md#which-credential-prepares-the-schema).

### `ferroehr definitions load`

```sh
ferroehr definitions load person.adls role.adls   # store each file, then exit
```

Stores each file in the definition store, in the order given, before
`serve` starts. An `.opt` file is an OPT 1.4 template and an `.adls` file an
ADL 2 archetype or template, whose parents and slot fillers come before it in
the list. Each file is validated and versioned exactly as the REST upload
(`POST /definition/template/adl1.4` or `/adl2`) would, and the command stops
at the first refusal, naming the file. A file whose id is already stored with
the same text is left alone, so the step runs at every start; one stored
under the same id with other text is refused, because a stored definition
never changes and a changed one takes a new version in its id.

A deployment whose [party mapping](config-authz.md#the-party-mapping) names
templates of its own runs it first, so the mapping finds them when the server
boots: as a one-shot compose service, a Helm init container or a setup step.
The [default demographic definitions](default-demographic-definitions.md),
which the default mapping names, need no load: the server stores them as it
boots.

### `ferroehr party-binding refill`

```sh
ferroehr party-binding refill   # rebuild the party binding side table under the configured mapping
```

Rebuilds the binding side table from the party versions under the
configured [party mapping](config-authz.md#the-party-mapping) and stores the
mapping's digest. Run it with every replica stopped after a change to the
templates, selectors, role, group or membership: it refuses while a replica
holds a live lease, and refuses a store in which two parties carry one
selector value, naming both. Run it after a change to `[authz.party_binding.patient]` too.
No start refuses that change, and a patient keeps the numbers the old mapping chose until the
refill or the next commit of their `PERSON`. A start does see a patient who has a number under
the new mapping and none stored. `patient_numbers` in the health then says that the mapping
changed and asks for the refill, and a look-up by number is refused until then. Such a refill
closes nobody's number in a store that had them all.

A refill of a store that had lost numbers keeps them closed until the patient index was asked
([numbers closed after a refill](config-integrations.md#numbers-closed-after-a-refill)), and prints how many.

A key issuer added or removed needs no refill: the running replicas fill and retire its keys themselves
([Changing the mapping](config-authz.md#changing-the-mapping)).

### `ferroehr party-binding check`

```text
ferroehr party-binding check [--admin <PARTY_ID>]... [--admin-key <ISSUER> <KEY>]...
                             [--migration <COMMITTER_NAME>]...
                             [--expected <FILE> [--expected-issuer <ISSUER>]]
```

The pre-flight of a migration to party binding. It reads the party versions
under the configured [party mapping](config-authz.md#the-party-mapping) and
writes nothing: the side-table categories are read from a refill inside a
transaction that is rolled back, so it runs before any boot fill and beside a
running server. It connects with the configured database credentials and
runs no migration. Under Docker Compose or Helm it runs in the server's
container ([Where the binary runs](#where-the-binary-runs)).

The report is a JSON document on stdout:

- `issuers`: per `identifier_issuer`, the `PERSON`s that carry a binding key;
- `duplicates`: every binding key, `userName` or `externalId` two `PERSON`s
  carry, which a fill refuses;
- `inactive` and `abandoned`: the key-bearing `PERSON`s whose head is
  `800|inactive|` or `801|abandoned|`;
- `side_table.provisional`: the provisional `PERSON`s that
  [just-in-time creation](config-authz.md#just-in-time-creation) created more
  than `[authz.party_binding] provisional_report_after` days ago (default 30)
  and that SCIM or an administrator has not completed, by container id and
  creation time, oldest first, with no name or other personal data;
- `unnamed`: the provisional `PERSON`s of any age that a first login created and
  whose issuer has no `create_at_login` grant in force that
  [names who its professionals are](../policy-examples.md#just-in-time-admission).
  The list goes by the issuer alone. FerroEHR does not keep which grant or `fhirUser`
  created a `PERSON`, so the list can hold a professional, and it is empty as soon as one
  grant names a group, a role or an identity provider of that issuer. To see every `PERSON`
  that a first login created, take the entries of `provenance` with `by` = `jit`;
- `side_table.unadopted`: the key-bearing `PERSON`s that perform no
  professional `ROLE`, which `adopt` has not reached;
- `side_table.basic_users`: every `[[authz.party_binding.basic_user]]` with
  the `PERSON` it binds today, or none;
- `provenance`: for each key, the committer of the version that introduced
  it and who that committer is under the provenance rule;
- `expected`: with `--expected`, every login of the file (one per line) that
  no live `PERSON` carries.

A key passes the provenance rule when the version that introduced it was
committed by a SCIM client, a client whose `ACTOR` holds or held a
`scim_provision` grant (its client identifier under its token issuer), by an
administrator, by a declared migration, or by just-in-time creation at a first
login of an issuer an `[auth.issuer.<name>.party]` table binds (a
`249|creation|` version carrying its description, committed
by the new `PERSON` itself). A stored version
records no role its committer held, so you name the administrators: by the
id of their `PERSON` with `--admin`, or by the `identifier_issuer` and value
of a key their `PERSON` carries with `--admin-key`. `--migration` declares a
migration by the committer name its versions carry. The report repeats what
you named.

The command exits non-zero, after printing the report, on a duplicate, a
mapped Basic user or expected login with no `PERSON`, or a key whose committer
fails the provenance rule.

### `ferroehr party-binding adopt`

```text
ferroehr party-binding adopt (--admin <PARTY_ID> | --admin-key <ISSUER> <KEY>)...
                             [--migration <COMMITTER_NAME>]... <PARTY_ID>...
```

Gives each listed `PERSON` a professional `ROLE`, so a prepared `PERSON` of
an existing deployment binds: a `ROLE` of the mapping's
`[authz.party_binding.professional_role]` template with the `PERSON` as
`performer`, and a new `PERSON` version listing it in `roles`. Every
adoption of one run is one demographic CONTRIBUTION, committed by the first
administrator you name (a `PARTY_IDENTIFIED` committer whose `external_ref`
is that administrator's `PERSON`), and each adopted `PERSON` gets one access
record through the configured `[audit]` trail. Adopt the existing persons
before the first SCIM provisioning run: without the `ROLE`, a `userName eq`
filter finds no User and the identity provider creates a duplicate.

The command applies the provenance rule of `check` with the same
`--admin`, `--admin-key` and `--migration` operator input, and refuses the
whole run, naming them, while any listed `PERSON`'s key was introduced by
another committer. It also refuses a party that is no live key-bearing
`PERSON` of a mapped template, an inactive or abandoned one, and a store in
which two `PERSON`s carry one selector value. A `PERSON` that already
performs the `ROLE` is reported under `already` and left alone. The report
is a JSON document on stdout with the CONTRIBUTION and each new `ROLE`.

### `ferroehr party-binding grant`

```text
ferroehr party-binding grant --issuer <ISSUER> --client-id <CLIENT_ID>
                             --operation <CODE> [--element <CODE>=<TEXT>]...
                             [--provider-issuer <ISSUER> --provider-id <ID>]...
```

Grants an operation of the `openehr_access` terminology to a client, on
the operator's authority: an `AGENT` carrying the client identifier under the
token issuer, unless an `ACTOR` names the client already, and a `ROLE` it
performs whose capability grants the operation, with one scope element per
`--element`, whose value is a `DV_TEXT`, and one `provider` element per
`--provider-issuer` and the `--provider-id` in the same position, whose value
is a `DV_IDENTIFIER` with that issuer and id, as a `write_care_relationship`
grant names the providers it writes for. It is the first grant of a new deployment, usually the
`scim_provision` of the client that provisions the administrators, since no
administrator can log in before their `PERSON` exists; every later grant is
an administrator's write through the Demographic API. The commits take the
path a Demographic API write takes, with the server's own committer: a code
`[authz.grants] allowed` does not admit, or an element named other than as
the operation reads it, refuses the run. A client that holds the operation
already gets nothing, so the command runs again safely. The report is a JSON
document on stdout naming the `AGENT` and the new `ROLE`, or `already`. The
operations and elements are on
[Operational policy](../operational-policy.md#how-a-request-reads-its-grants).

```sh
docker compose exec ferroehr /usr/local/bin/ferroehr party-binding grant \
  --issuer https://login.example.org/machines --client-id entra-provisioning \
  --operation scim_provision \
  --element binding_issuer=urn:example:login --element token_scope=ferroehr/scim
```

### What an operator does to the record

```text
ferroehr dump <directory>    ferroehr load <directory>
ferroehr integrity verify | rebuild-nodes
ferroehr archive ehrs | restore-ehrs | parties | restore-parties
ferroehr ehr-access repair
ferroehr party delete
ferroehr recovery replay | close | accept-gap
ferroehr party-binding rekey
ferroehr pmir undone-merges | undone-merge | decide
ferroehr access-log erase
ferroehr definitions delete-template | delete-archetype | delete-artefact | delete-query | repair-artefact
ferroehr audit-delivery list | retry | retry-all | dismiss | forget
```

Each runs beside a running server, on the server's own configuration and database
roles, and takes `--operator <name>`. It leaves the audit record a request would,
naming that operator and the operating-system account. What names a person, such as
the id of an EHR or a party or a new binding key, is read from a file or standard
input, since every account of a machine can read its command lines. The commands
are described where their subject is:
[dump, load and integrity](../storage-admin-apis.md),
[archiving, deleting and re-keying](../operations-admin-apis.md),
[definitions](../templates-validation.md#deleting-a-template),
[audit delivery](../audit.md#how-a-record-is-delivered),
[unreadable access settings](../access-control.md),
[undone merges](config-integrations.md),
[what was withdrawn before a restore](../database-operations.md#what-was-withdrawn-is-back) and
[an erasure from the access log](../ehds-logging.md#retention-and-who-chooses-it).

### `ferroehr access-log …`

```text
ferroehr access-log checkpoint                          # seal the head of the log, print the checkpoint
ferroehr access-log verify [--checkpoint <file>]        # verify against the newest or a kept checkpoint
ferroehr access-log export --ehr-id <id> [--output <file>]
ferroehr access-log import --input <file>
```

The access log's integrity and transfer, described on the
[audit page](../audit-integrity.md#seals-checkpoints-and-the-transfer-of-a-log). `checkpoint`
and `export` need the keyring's OpenPGP key (`record.signing.mode = "pgp"`).
`verify` prints each finding and exits 1 when the log does not verify, so a
scheduled job can alert on it; pass `--checkpoint` a checkpoint you kept
outside this system to verify against it. `import` reads an export another
system wrote, verifies it against its checkpoint and
`[audit.access_log] trusted_key_files`, and records the import as an entry
of this system's log.

### `ferroehr audit-chain …`

```text
ferroehr audit-chain seal                    # seal the system records, print the newest seal
ferroehr audit-chain verify [--seal <file>]  # verify against the newest or a kept seal
```

The system records are the records outside the access log, described on the
[audit page](../audit-integrity.md#seals-checkpoints-and-the-transfer-of-a-log). Both need
the keyring's OpenPGP key (`record.signing.mode = "pgp"`) to seal or to
verify a seal. `verify` prints each finding and exits 1 when the records do
not verify; pass `--seal` a seal you kept outside this system to verify
against it.

### `ferroehr healthcheck`

Asks the running server's `GET /health/readiness` and exits 0 on `200`, 1
otherwise, with the reason on stderr: the container `HEALTHCHECK` and the
Kubernetes exec-probe fallback. A draining server answers `503`, so it reads
unhealthy. The subcommand loads the same configuration as the server (file,
environment, `--set`) and asks the `server.listen` port under
`server.base_path`, on the loopback when the server listens on every
interface. With `[server.tls]` set it speaks TLS and accepts exactly the leaf in
`server.tls.certificate_file`, presenting `server.tls.healthcheck_identity_file`
to a listener that requires a client certificate. It waits three seconds for
the answer.

### `ferroehr usage-report --print`

```text
ferroehr usage-report --print                  # the start report
ferroehr usage-report --print --event daily    # the daily report, with its metrics
```

Prints the exact JSON body of the [usage report](../usage-report.md) this
instance would send now, on one line to stdout, and sends nothing. It loads the
same configuration as the server and connects to the database to read the
instance id and the shared metrics window, writing nothing. Notes go to stderr:
a sample id when the database holds none yet, and a line saying so when the
report is off. `--print` is required; printing is the only action.

### `ferroehr report`

```text
ferroehr report                              # writes ferroehr-report-<UTC time>.json here
ferroehr report --output /tmp/report.json    # writes to the path you name
ferroehr report --output -                   # writes the JSON to stdout
```

Writes one JSON document naming what this deployment runs. Attach it to a
complaint, a non-conformity finding or a serious-incident report: it is the
"which FerroEHR does this deployment run" answer those start from. It loads the
same configuration as the server and must pass the same validation. It reads
the databases and writes nothing to them.

| Part | What it holds |
|---|---|
| `manifest` | every part below with its status (`included`, `partial` or `unavailable`) and, for the last two, the reason |
| `build` | version, commit, build date, `rustc`, the active `deployment.spec_profile` and the specification versions it selects, the PostgreSQL target, the audit posture, and the manufacturer |
| `image` | named in the manifest only: a running binary cannot read the digest of the image it was started from, so attach `docker inspect --format '{{index .RepoDigests 0}}' <image>` or the pod's `status.containerStatuses[].imageID` |
| `target` | the CPU architecture and operating system the binary was built for, and whether it is a debug build |
| `features` | the optional integrations compiled in (`fhir`, `multimedia`) |
| `openehr_crates` | each `openehr-*` crate the binary links, with its version |
| `openehr_crates_origin` | `published` in a release build, whose `openehr_crates` versions are the ones that release published to crates.io; `source_tree` in any other build, a pre-release included, whose versions are the source tree's manifests |
| `licence` | the licence summary `GET /management/status` serves (state, use, licensee, last valid day, what the configured token contributed); never the token |
| `deployment` | the deployment profile, the open gaps and the accepted ones, measured over the databases, or from the configuration alone when they do not answer |
| `schema` | for each database, the highest migration version applied and the highest this build embeds, per schema |
| `configuration` | the effective configuration as `config check` prints it |

The crate versions on `main` are a floor below the line on crates.io: the
release that publishes the crates picks the version and writes it into its
checkout before it builds the server, so only a release build can name the
published version. A pre-release publishes no crates, and a build from source
names the version its manifests hold, which may be an older published version
than the code it links. Read `openehr_crates_origin` before you look a version
up on crates.io.

Nothing in it identifies a person: it reads no clinical, demographic or audit
table. Every secret in the configuration shows `***`, every URL shows `***` in
place of its user name and password, and a database error quoted as a reason
has each configured database user name and password masked too. A database
that does not answer within 15 seconds leaves the `schema` part out and names
it `unavailable` with `unreachable: …` as the reason.

## Zero-config boot and the production checklist

With no file and no environment, the effective configuration is: listener
`0.0.0.0:8080` at the ITS-REST base path with Swagger UI, reading bodies up to
64 MiB; the database at the
built-in development DSN with migrations applied at boot; RBAC on; signing on in
`digest` mode with read-time verification strict; the audit trail on with only
the local store; no caller rate limit; logs in `auto` format at `info`; **and every
integration off**. The one outbound connection on by default is the
[usage report](../usage-report.md), which `usage_report.enabled = false`
switches off.

One thing that configuration does *not* do is serve requests.
`auth.enabled` defaults to `true`, and **authentication enabled with no
mechanism configured is a boot error** rather than a running server that refuses
everything: RFC 9110 §11.6.1 requires a `401` challenge to name a scheme
applicable to the resource, and a server with no mechanism has none: it could
only refuse every request while advertising a scheme it does not implement. The
error names the three ways out: add `[[auth.basic.users]]`, add an `[auth]`
issuer, or set `auth.enabled = false` for development. So a bare `docker run` of
the image with no configuration stops at startup with that message, while the
downloadable Compose quickstart boots because it ships a user.

For production, set at least:

- **`database.url`:** the real DSN, via `FERROEHR__DATABASE__URL` from a secret or a
  `url_file`-mounted value, never inline in a world-readable file. Leaving the
  development default in place is warned about loudly at every boot.
- **`database.migrations = "verify"`** with the schema applied out of band, so the
  serving role needs no DDL rights, plus **`database.migrate_url`** naming the
  credential that reads every schema's migration state at boot. The serving
  credential cannot.
- **`deployment.profile = "production"`** once the deployment holds real
  personal data. The server then refuses to start while a separation is open
  and not accepted by name, instead of running as a sandbox that looks
  identical.
- **an authentication mechanism:** a Basic user store and/or an `[auth]` issuer.
- **`telemetry.format = "json"`** for cluster log collectors.
- **`api.cors`** stays `false`; **`api.openapi_ui`** per
  posture.
- **`api.system_id`:** this deployment's own openEHR system identifier.
  Choose it before the first EHR is created: it is stored with every EHR, audit
  entry and version identifier, and changing it later never rewrites what is
  already committed.
- **`management.*`** per posture. A dedicated `management.listen` is recommended
  so the introspection surface is never reachable on the clinical listener, and
  every endpoint stays `off` until you name a level for it.
- **TLS everywhere a transport supports it:** `server.tls` (or a
  TLS-terminating ingress), HTTPS for the object store; the
  audit syslog feed always speaks TLS.
- **real secrets via the environment or a `*_file` sibling**, never inline.

Before a deployment holding real patient data goes live, work through the
[go-live checklist](../security/go-live-checklist.md): it turns each item above
into something you run and read back, and adds the privacy and audit checks a
controller is asked for.

## What belongs in a mounted file (versus the environment)

The environment sets an issuer key by key under its name
(`FERROEHR__AUTH__ISSUER__STAFF__ISSUER`), and an array of tables only by
element index, so the **issuers**, their **party tables** and the
**Basic-auth user store** read more clearly from a file.

Genuinely file-shaped material (the **PGP signing key**, the **ATNA and
terminology-server PEMs**, a **JWKS blob**) is referenced by an
in-TOML `*_path` / `*_file` key pointing at a mounted path. On Kubernetes the
chart's `config.files` map materialises each entry under `/etc/ferroehr/`,
read-only, from a Secret.

Prefer a `*_file` sibling over the environment form for any secret in a
container: an environment value is readable through `/proc/<pid>/environ` and is
inherited by every child process the container spawns.

Everything else is a plain key you can set in the file or override with a
`FERROEHR_*` variable.

For a worked development example (the server section, CORS, admin, management
and the Basic-auth user store) read the configuration carried inline in the
quickstart `docker-compose.yml`; see [Docker Compose](compose.md).

## Variables outside the server's namespace

The PostgreSQL init container's variables are `PG_INIT_USER`, `PG_INIT_PASSWORD`
and `PG_INIT_DB`; they configure the database container, not the server, and
sit outside the server's reserved `FERROEHR_` namespace.

Inside that namespace, a handful of names are deliberately **not** configuration
keys and pass the strict sweep untouched: `FERROEHR_CONFIG` (the config-file
pointer), the build-stamp variables, and the Compose parameterization (image tags, host ports,
CPU and memory limits). They keep a single `_` by design, which is exactly what
distinguishes them from configuration keys, and why a single-underscore
misspelling of a real key is reported at boot with the uniform spelling it
should have had.

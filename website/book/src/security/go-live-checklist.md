# Go-live checklist

Run this before a FerroEHR deployment holds real patient data. Every item is
something you set and then read back from the running system, because a
separation that was configured and never verified is a separation nobody has
seen work.

None of it makes a deployment compliant with anything. It is the set of
technical properties the software can hold, checked rather than assumed. The
organisational half stays yours.

<!-- toc -->

## 1. Role separation, verified from outside

Create the four domain roles, give each login role membership of exactly one,
and point each pool at its own DSN:

```toml
[database]
url             = "postgres://app_ehr:***@pg:5432/ferroehr"
migrate_url     = "postgres://ferroehr_migrator:***@pg:5432/ferroehr"

[database.party]
url = "postgres://app_party:***@pg:5432/ferroehr"
```

Then check it:

```shell
ferroehr db verify
```

It exits 0 only when the database carries exactly this build's migrations and
no runtime role can read a domain it does not own, and it issues no DDL doing
it. A breach names the role, the object kind and the schema-qualified object.
The server runs the same check at every boot and refuses to serve on a breach,
so this is the early warning rather than the only one.

The statements that create the roles, and what each one may reach afterwards,
are [Operations → Database roles](../database-operations.md#database-roles-and-least-privilege)
and [the threat model](../threat-model.md#what-each-database-credential-can-reach).

> [!WARNING]
> A login role that is a member of two domain roles crosses the boundary that
> `ferroehr db verify` reports as intact: the check measures the group roles.
> Give each login role one membership. The clinical login role's membership in
> `ferroehr_clinical` also covers the local Audit Record Repository, which that
> role writes; it holds no grant in the other two domains.

- [ ] Four domain roles exist, each `NOINHERIT` and a member of no other.
- [ ] Each login role is a member of exactly one domain role.
- [ ] PostgreSQL runs with
  [`log_error_verbosity = terse`](../installation/config-server.md#keeping-values-out-of-postgresqls-log)
  and logs to `stderr` or `syslog`. A `csvlog` or `jsonlog` is kept as patient data.
- [ ] `ferroehr db verify` exits 0.

## 2. The deployment profile is `production`, and the server boots

```toml
[deployment]
profile = "production"
```

Under `production` the server refuses to start while a separation is open and
not accepted by name. The refusal lists every open gap with its finding and its
remedy, so one boot tells you the whole list:

```text
deployment.profile = "production" refuses to start: this deployment has not
made the separations production asserts. Make them, or accept each one by name
in deployment.accepts (which is then stated on every boot and on /management/status):
  - shared_credential: ...
```

The gaps are `shared_credential`, `shared_cluster`, `open_subject_namespace`,
`audit_off`, `no_category_map`, `open_ehr_access_default`,
`migrate_on_runtime_credential`, `auth_off`, `rbac_off`, `plaintext_listener`,
`plaintext_audit_feed`, `plaintext_object_store`, `unverified_database`,
`merges_not_followed` and `withdrawals_not_kept`. `shared_cluster` is read from
`pg_control_system().system_identifier` on each pool, the audit pool included,
rather than from the DSN text, so two names for one cluster do not pass it.

One of them is a shipped compatibility default, kept as it is because the
conformance instrument and the development stacks need it: the `EHR_ACCESS`
default is `open`. A production deployment either changes it, or names it in
`deployment.accepts` and carries the decision. The audit trail has no fail
mode: it refuses an access it cannot record.

`plaintext_listener` opens whenever the main listener speaks plain HTTP on an
address reachable off the host. Behind a TLS-terminating ingress, accept it by
name: the entry records that the ingress carries the encryption. It also opens
when a separate management listener (`management.listen`) is set, because that
listener binds every interface and never speaks TLS: unset the port so the
surface shares the main listener, or accept the gap by name and keep that port
off any network clinical clients or the internet reach.

The syslog feed has no gap of its own: it sends over RFC 5425 TLS only.


`plaintext_audit_feed` opens when the audit FHIR feed (`[audit.fhir_feed]`) is on
with an `http://` URL, and `plaintext_object_store` when the multimedia store is
on with `an http:// url = true`. Use `https://` for both, or accept the gap by name
where the repository or the store is reached on a trusted segment.

`merges_not_followed` opens when the server asks a patient identity source
(`record.subject_index = "pixm"`) and has no `[pix]` table. After a merge there, a
lookup finds the survivor's EHR alone. Subscribe with
[`[pix]`](../installation/config-integrations.md#pix) before real patients.

`withdrawals_not_kept` opens when there is no `[recovery]` table. After a restore nobody
can then say what was erased, restricted or opted out of since the backup. Keep the
[journal of withdrawals](../database-operations.md#with-a-journal-of-withdrawals) on another
disk before real patients.

`unverified_database` opens when a database URL to a host on the network
names an `sslmode` short of `verify-full`, `require` included, since it
encrypts to whoever answers. End every such URL in
`sslmode=verify-full&sslrootcert=<your CA>`. The refusal lists each URL
under the gap by its key and its mode, as the family's shared transport rule
in `ferrohealth-config` words it:

```text
database.party.url names sslmode=require, which does not verify the server's certificate and host name; a host on the network asks for sslmode=verify-full (PostgreSQL 19 documentation, section 32.19, Table 32.1)
```

A gap you have decided to run with goes in `deployment.accepts` by name. It is
then stated on every boot and on `GET /management/status`, so it is run
rather than hidden.

- [ ] `deployment.profile = "production"` and the server starts.
- [ ] `[authz.rbac] ehr_access_default` is the value this deployment
      intends, not the one it inherited.
- [ ] Every entry in `deployment.accepts` is a decision someone recorded, not a
      leftover.
- [ ] `GET /management/status` shows the profile and an accepted-gap list you
      recognise.

## 3. The pseudonym namespaces are declared

```toml
[privacy]
subject_namespaces = ["your-pseudonym-service"]
```

Empty is the default, and empty means the subject rule is out of force:
whatever a client sends becomes the clinical subject reference. Declaring a
namespace turns the rule on. From then on `EHR_STATUS.subject.external_ref`
must name a listed namespace and carry a UUID, the server stamps `ehr.posture`,
and a database trigger refuses a non-UUID subject whichever session writes it.

The name is a deployment fact: it identifies the service that mints your
pseudonyms, and no server can invent it for you. FerroEHR mints none; under
the IHE patient identity source it is the clinical domain's assigning
authority, `pixm.assigning_authority`.

- [ ] `subject_namespaces` names at least one namespace.
- [ ] The `open_subject_namespace` gap no longer appears on
      `GET /management/status`.

## 4. Backups, one per domain

Backups leave the database with none of the grants attached, so one dump per
cluster undoes the split. Configure one per domain, each with its own
credential and its own volume. On Kubernetes that is the `backup` values:

```yaml
backup:
  enabled: true
  clinical:
    existingSecret: ferroehr-backup-clinical
    persistentVolumeClaim: ferroehr-backup-clinical
  party:
    existingSecret: ferroehr-backup-party
    persistentVolumeClaim: ferroehr-backup-party
```

Each credential is a read-only role on its own domain, and it cannot be the
pool's: each domain's runtime role is revoked from the other domains, so a dump
taken through one would be silently partial. The chart refuses to
render when two domains name the same claim, which is the mistake that quietly
puts the join back together.

Three things the chart does not do: it provisions no storage, it prunes no old
dumps, and no network policy of ours selects the dump pods.

- [ ] Two dumps, two credentials, two volumes, and a third set for the audit
  domain when it has a database of its own.
- [ ] The demographic volume has the narrower audience.
- [ ] With FerroPIX: its database is saved too, always after the clinical dump, and its
  sealing key lies somewhere else than the dumps
  ([why the order matters](../database-operations.md#restoring)).
- [ ] A restore has been rehearsed on a clean machine, up to a patient found by the
  hospital's own number, and the rehearsal is recorded.
- [ ] Retention and pruning of the dumps is somebody's job, and they know it.

## 5. The audit trail is on, durable, and kept long enough

```toml
[audit]
enabled = true
purpose_header = "x-purpose-of-use"
```

Auditing is on by default with the local store as the sink. What a production
deployment adds is a copy off the box, because a local repository shares the
blast radius of the database it audits:

```toml
[audit.syslog]
url = "tls://arr.example:6514"

# or, for a RESTful ARR
[audit.fhir_feed.endpoint]
url = "https://arr.example/fhir"
```

Every record is written before its response, and a request whose record
cannot be written is refused with `503`, so "no unaudited access" holds
without a setting.

Decide the access log retention and write it into the access policy
(`ACCESS_POLICY.log_retention`): whether EHDS binds you, the period, and each
floor and ceiling your law sets with its provision, such as the five Dutch
years of the [Besluit vaststelling bewaartermijn logging](https://wetten.overheid.nl/BWBR0042391)
or the German three-year ceiling of SGB V § 309 Abs. 1. Until you do, every
entry is kept without end and the `log_retention` readiness indicator reads
`degraded`. The [audit trail page](../ehds-logging.md#retention-and-who-chooses-it)
sets out the rules a policy write is refused under.

Verify the seals work before you need it:

```sh
ferroehr audit-chain verify
ferroehr access-log verify
```

- [ ] `[audit] enabled = true`.
- [ ] A copy is forwarded off the box, to a sink the server's own identity
      cannot rewrite.
- [ ] `ACCESS_POLICY.log_retention` is written, and the `log_retention`
      indicator no longer reads `degraded`.
- [ ] `ferroehr audit-chain verify` and `ferroehr access-log verify` report
      the trail intact on a healthy trail.

## 6. Schema preparation runs on its own credential

Preparing the schema spans every schema at once: the DDL of all four migration
sets under `migrations = "apply"`, all four `_sqlx_migrations` bookkeeping tables
under `"verify"`. No least-privilege runtime role can do either, `ferroehr_clinical`
included, so `[database] migrate_url` names the credential that can. Unset, it falls
back to `[database] url`, which is the single-credential posture.

[Docker Compose for real data](../installation/compose-production.md) and the [Helm
chart](../installation/kubernetes.md#the-four-database-logins) come with this done: four
logins, of which the server holds none that can change the schema.

- [ ] `[database] migrate_url` (or `migrate_url_file`) is set.
- [ ] `migrations = "verify"` if the schema is applied out of band, with
      `ferroehr db migrate` run under the migrator DSN first, and `migrate_url`
      on a login of `ferroehr_verifier`.
- [ ] `ferroehr report` names neither `shared_credential` nor
      `migrate_on_runtime_credential` among its gaps.

## 7. Callers are bound and rate-limited

Every person is bound to a demographic `PERSON` before their issuer is
trusted ([Who is the committer](committer.md)), and each caller is held to a
rate.

- [ ] Every professional is provisioned through SCIM, adopted, or admitted by
      just-in-time creation before their issuer is added
      ([bootstrap and migration](../installation/party-binding-migration.md)).
- [ ] `[server.caller_rate]` is set. It limits each authenticated caller on
      the clinical API, is kept per replica, and is off unless configured
      ([`[server.caller_rate]`](../installation/config-server.md#servercaller_rate-per-caller-request-rates)).
- [ ] Every federation agreement carries its own `requests_per_second` and
      `burst`; its commit is refused without them
      ([federation agreements](../operational-policy.md#federation-agreements)).

## 8. The paperwork exists

- [ ] A data protection impact assessment has been carried out and signed off.
      The technical half is [the DPIA page](dpia.md); the purposes, the lawful
      basis and the organisational measures are yours.
- [ ] The Art. 30 record of processing is written. The template is
      [Records of processing](records-of-processing.md).
- [ ] The processor agreements are in place for the database operator and every
      configured peer.
- [ ] Somebody has read
      [what the software cannot do for a data subject](../compliance/shared-responsibility.md).

## 9. The database volumes and backups are encrypted at rest

FerroEHR stores queryable JSONB and encrypts no field before it reaches
PostgreSQL: the party store, the clinical store and the audit trail sit in the
database as written. GDPR Art. 32(1)(a) names encryption as a measure for this
risk, and the layer that carries it is the storage under the database. Encrypt
every volume a database cluster writes to, its WAL and replicas included, and
every backup and dump, with keys held outside the database host.

National identifiers are not among what the CDR holds: they belong in the
master patient index, and the CDR holds the subject only as a pseudonym
([Privacy & data minimisation](../installation/config-privacy.md#national-identifiers-belong-in-the-master-patient-index)).

- [ ] Every volume of every database cluster, primary and replica, is encrypted
      at rest.
- [ ] Every backup and dump volume or object store is encrypted at rest.
- [ ] The keys are held outside the database hosts, and who can use them is
      recorded.

## What this checklist does not cover

- **Your identity provider.** Every authorization stage reads claims it
  asserted. Its token lifetimes, binding and revocation are outside the
  software.
- **The platform.** Host hardening, network policy, image admission and secret
  management are
  [Cluster hardening](../installation/kubernetes-hardening.md).
- **Clinical governance.** Validation checks structure, invariants and
  terminology bindings. It does not know whether a recorded fact is true.

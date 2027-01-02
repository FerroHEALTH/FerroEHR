# Database roles, migrations and backup

The PostgreSQL side of running FerroEHR: the least-privileged roles, applying the
migrations, and backing up and restoring each domain.

<!-- toc -->

## Database roles and least privilege

FerroEHR connects to an **external** PostgreSQL 18 or 19 (19 is the default): a managed service or an
operator-run cluster, never a chart-side sidecar, because a database holding
PHI must be independently backed up and recoverable. The server carries only a
connection string, ideally sourced from a secret.

[Docker Compose for real data](installation/compose-production.md) and the [Helm
chart](installation/kubernetes.md#the-four-database-logins) run on four of the roles below,
each a login of its own, and have the commands that make them. The quickstart runs on one.

The database never runs as a superuser at runtime. Two roles cover
provisioning and migration:

| Role | Purpose | Used by |
|---|---|---|
| owner | owns the database | provisioning only |
| `ferroehr_migrator` | runs the schema migrations; owns the helper functions | the migration step |

and four cover serving, split by **pseudonymisation domain**, the clinical
record and the identity of its subject:

| Role | Reads and writes | Barred from |
|---|---|---|
| `ferroehr_clinical` | `clinical`, archival tier included | `party` |
| `ferroehr_party` | `party`, archival tier included | `clinical` |
| `ferroehr_clinical_reader` | read-only over `clinical` | `party` |
| `ferroehr_party_reader` | read-only over `party` | `clinical` |

The migrations create these roles idempotently, apply the per-schema grants,
**and revoke every other domain explicitly in both directions**, and revoke the
ability to create objects in the public schema. All four are `NOINHERIT` and
none is a member of another, so a boundary cannot be crossed by picking up a
membership. GDPR Art. 4(5) defines pseudonymisation as processing where
attribution to a person needs additional information "kept separately and
subject to technical and organisational measures", and Art. 32(1)(a) names it a
security measure for health data
(<https://eur-lex.europa.eu/eli/reg/2016/679/oj>); EDPB Guidelines 01/2025
require that separation to hold against internal actors, operators with
database access included.

Each serving role holds `SELECT`/`INSERT`/`UPDATE`/`DELETE` on its own domain's
tables, `EXECUTE` on the `ext` helper functions, and `MAINTAIN` on its store's
tables, and nothing else: it is not
a superuser, and cannot create, alter or
drop a table, index, schema or role. On the audit trail it is narrower still:
it may record an event and stamp it forwarded, and it holds no privilege that
can rewrite or remove one (see [Audit](audit.md)).

`MAINTAIN` is there so the server can keep those tables' planner statistics
(see [Planner statistics](#planner-statistics)).
It also allows `VACUUM`, `CLUSTER`, `REINDEX` and `LOCK TABLE` on exactly
those tables. The role can already write every row of them, so what it adds
is the locks and index rebuilds those commands take. The reader roles do not
hold it.

### Turning the schema split into a role split

The **schema** separation is unconditional: the server always reads and writes
parties in `party`, whatever it authenticates as, and each of the three pools
carries only its own schema on its `search_path`. The **role** separation is a
deployment choice, and it is one configuration table per domain:

```toml
[database.party]
url = "postgres://ferroehr_party:***@pg:5432/ferroehr"
```

(or `url_file`, for a mounted secret). With a domain's `url` set the server
opens that pool on that credential, and a flaw that reaches one of them reaches
one domain. Left unset, the domain uses `[database].url` and the separation is
schema-only. Set both domains and no credential the server uses can join a
party to its EHR in SQL; the crossing happens in the application, over
two connections, and is recorded as an access event (see [Security → Resolving
across the boundary](pseudonymisation.md#resolving-across-the-boundary)).

A DSN that names another host moves the domain to a **database or cluster of its
own**, which is the separation a schema cannot make: a base backup, WAL
archiving and physical replication carry every schema of a database together
([PostgreSQL 19, Backup and
Restore](https://www.postgresql.org/docs/19/backup-dump.html)).

A commit's access decision rests on this replica's copies of the party
store, so a change of a grant, role, scope, client, caller fact,
representation, membership or login binding raises an **access fence** in
the clinical database for the parties those copies read it by, and a commit
decided before the fence writes nothing and answers `503`
`access-refreshing`. With both domains in one database the party commit
raises the fence in its own transaction; with **separate databases** the
server copies it into the clinical database before the change answers. The
change then waits until every clinical transaction that could land a write
without seeing the fence has ended, at most twice `[database]
statement_timeout`, and answers `503` if that bound passes: a longer
transaction, such as an archive load, makes a withdrawal answer `503` until
it ends, never a success it could still overtake. Every pooled connection
also sets `idle_in_transaction_session_timeout` to the same
`statement_timeout`, so a session stuck idle in a transaction cannot hold
withdrawals past that bound; a clinical write whose audit record took that
long to write fails with nothing committed rather than committing after the
stall. Once a withdrawal has answered, no write decided
under the withdrawn grant can still land, in either layout. The clinical
database knows each party only by a keyed digest whose key the party
database holds, so the clinical database alone cannot reverse one. A
restored party database, or a new key, starts a new fence epoch, which no
older fence row shadows.

Two boot checks make the posture honest. Two domains configured on **different**
DSNs that authenticate as the **same** database role are refused: a separation
that exists only in the configuration reads as one that holds, which is worse
than none. And a domain role that does not exist is a warning under
`deployment.profile = "sandbox"` and a refusal under `production`: absent roles
mean absent grants, and the boundary check would otherwise pass by having
nothing to measure.

### Which credential prepares the schema

**None of the domain credentials.** Preparing a database spans every schema in
it at once: the DDL of each resident migration set under `[database] migrations = "apply"`,
and their `_sqlx_migrations` bookkeeping tables under `"verify"`: a read, but a
read across the whole database. Each runtime role holds exactly one domain, so
none can do it, and `verify` is not the exception: a role that is a member of
`ferroehr_clinical` and nothing else is refused on the very first set: it
cannot read the `ext`, `party` or `audit` bookkeeping.

So the credential that prepares the schema is named separately, and the server
uses it for that one boot step:

```toml
[database]
url = "postgres://ferroehr_clinical:***@pg:5432/ferroehr"
migrate_url = "postgres://ferroehr_migrator:***@pg:5432/ferroehr"

[database.party]
url = "postgres://ferroehr_party:***@pg:5432/ferroehr"
```

`migrate_url` prepares every domain that reaches the same DATABASE it does,
which is all of them in the posture above: three credentials, one database. A
domain whose DSN reaches a DIFFERENT database is prepared there on that
database's own migrator, `[database.<domain>]` migrate_url`, because
`migrate_url` names one database and a relocated domain is not in it; unset, it
falls back to the domain's own DSN, which a DML-only role cannot use. Which case a domain is in is read from the server itself
(`pg_control_system()` and `current_database()`), never from the DSN text: two
DSNs that differ only in their credential reach the same database.

(or `migrate_url_file`, for a mounted secret). The connection is opened for
preparation and closed again: no pool is held on it, and no request is ever
served through it. Left unset it falls back to `url`, which is exactly what a
single-credential deployment has always run; its behaviour is unchanged by
this key existing.

**A server that only verifies needs less.** Under `migrations = "verify"` it reads which
migrations ran and changes nothing, so give `migrate_url` a login of the role
`ferroehr_verifier` there, and keep the migrator's login for the step that runs
`ferroehr db migrate`. The role reads the `_sqlx_migrations` table of each schema and no
other table, and the running server then holds no credential that can change a schema:

```toml
[database]
migrations = "verify"
url = "postgres://ferroehr_clinical:***@pg:5432/ferroehr"
migrate_url = "postgres://a_verifier:***@pg:5432/ferroehr"
```

`ferroehr db migrate` grants the role its reads each time it runs, so a role you make
later gets them with the next one. The server refuses to start when the role reaches
anything else, and names it.

A credential that cannot read a set is told which schema and which role, so
the fix is visible from the message:

```text
database role `app_ehr` cannot read the migration state of schema
`ext`: … point `[database] migrate_url` (or `migrate_url_file`) at the credential
that prepares the schema — unset, it falls back to `[database] url` — and, for a
domain in a database of its own, `[database.<domain>]` migrate_url` at that
database's migration credential
```

Either way the server **refuses to boot** when the grants themselves are wrong:
a self-check enumerates every table, view, sequence and function in each
domain and fails, naming the role and the object, if either runtime role can
read across the boundary. `ferroehr db verify` runs the same check. When the
four roles do not exist at all (the development, compose and test-harness case,
where the migrator holds no `CREATEROLE`) the check warns rather than inventing
a failure: under `deployment.profile = "production"` it refuses, because absent
roles mean absent grants and there is then nothing to measure.

On Kubernetes the same choice is chart values, mounted as files the same way
the clinical DSN is, so no credential enters the pod's environment:

```yaml
database:
  existingSecret: ferroehr-db                 # postgres://ferroehr_clinical:…
  party:
    existingSecret: ferroehr-db-party         # postgres://ferroehr_party:…
  verifyExistingSecret: ferroehr-db-verify    # postgres://ferroehr_verifier:…
migrations:
  job:
    existingSecret: ferroehr-db-migrate       # postgres://ferroehr_migrator:…, in the Job alone
```

The chart refuses to render while one of the four is missing.

Provisioning the roles is yours in both cases. The migrations create them
only when the migrator holds `CREATEROLE` and skip them with a `NOTICE`
otherwise, so on a managed database (where the migrator usually does not)
create them before the first deploy:

```sql
CREATE ROLE ferroehr_clinical NOLOGIN NOINHERIT;
CREATE ROLE ferroehr_party NOLOGIN NOINHERIT;
CREATE ROLE ferroehr_clinical_reader NOLOGIN NOINHERIT;
CREATE ROLE ferroehr_party_reader NOLOGIN NOINHERIT;
CREATE ROLE ferroehr_verifier NOLOGIN NOINHERIT;
```

then give each login role membership of exactly one of them. The last one is for a
server that verifies its schema, as above.
`ferroehr db verify` tells you whether the boundary holds afterwards.

The local Audit Record Repository is written on its own pool
(`[database.audit]`), and the `audit` schema is granted to `ferroehr_clinical`
(record an event, stamp it forwarded, run the retention reaper, verify the
chain) and to `ferroehr_clinical_reader` (read it and verify the chain). A
clinical login role that is a member of `ferroehr_clinical` alone writes its own
access log; no extra membership is needed. The audit trail is not a
pseudonymisation domain, so this grant adds no reach into `party`.

The quickstart creates the four domain roles and grants the clinical and party domains to
its single login, which owns the database. That
demonstrates the schema separation and exercises the boot self-check. It is
**not** the credential separation, and not the form for patient data:
[Docker Compose for real data](installation/compose-production.md) is.

### Move a store to the four logins

`separate-logins.sql` of the release makes the four logins, on an empty database and on a
store that ran on one login ([Compose](installation/compose-production.md#move-a-store-of-the-quickstart),
[Kubernetes](installation/kubernetes.md#move-a-store-that-ran-on-one-login)). It hands the
schemas to `ferroehr_migrator` and drops the old login, so it first looks whether that can
end well. When it cannot, it stops with the reason and changes nothing:

| It says | What to do |
|---|---|
| the server could not work on the new logins | [A store made without the roles](#a-store-made-without-the-roles) |
| a name such as `ferroehr_clinical` owns the schemas | rename that login, then the same section |
| the schemas belong to the first superuser | the store came from a dump restored without `--role`: [restore](#restoring) it again |
| the old login is in use in another database | give what it owns there to another role first |
| no superuser | [Without a superuser](#without-a-superuser) |

#### A store made without the roles

The migrations grant each role its rights only when the role exists. A store that a login
without `CREATEROLE` made, on a server where nobody made the roles, has none of these rights,
and no later migration gives them. An empty database that the same release prepares has them
all, so copy them from there.

The commands need a superuser and the client programs of the server's own version. Set
`PGHOST` and `PGUSER`, stop FerroEHR and make a backup. If the old login itself has the name of one
of the roles, rename it now, for instance with
`ALTER ROLE ferroehr_clinical RENAME TO ferroehr_before`. Then make the roles and the empty
database:

<!-- smoke:rights-database -->
```shell
createdb ferroehr_rights
psql --dbname=ferroehr_rights --file=separate-logins.sql
```

Give `ferroehr_migrator` a password (`\password ferroehr_migrator` in `psql`), and run
`ferroehr db migrate` against `ferroehr_rights` on that login, as in [Applying
migrations](#applying-migrations). Use the release that served the store last. Then copy the
rights, and move the store:

<!-- smoke:rights-copy -->
```shell
pg_dump --dbname=ferroehr_rights --format=custom --schema-only --strict-names \
  --schema=clinical --schema=clinical_door --schema=ext --schema=audit \
  --schema=party --schema=party_door --file=rights.dump
pg_restore --list rights.dump | grep -E '^[0-9]+; [0-9]+ [0-9]+ (DEFAULT )?ACL ' > rights.list
pg_restore --dbname=ferroehr --single-transaction --use-list=rights.list rights.dump
dropdb ferroehr_rights
psql --dbname=ferroehr --file=separate-logins.sql
```

The dump holds rights and no data. CI runs these commands on a store that a login without
`CREATEROLE` made (`docker/production-test.sh`).

#### Without a superuser

A managed service gives you an administrator who is no superuser, and PostgreSQL lets nobody
else hand over what another login owns. So a store does not move there where it stands. It
moves through a dump into a new database:

1. As an administrator with `CREATEROLE`, make an empty database that you own, and run
   `separate-logins.sql` in it. Then run `GRANT ferroehr_migrator TO CURRENT_USER`.
2. [Restore](#restoring) your dumps into it with `--no-owner --no-privileges
   --role=ferroehr_migrator`.
3. Copy the rights from an empty database as [above](#a-store-made-without-the-roles), with
   `--role=ferroehr_migrator` on the `pg_restore` command.
4. Run `separate-logins.sql` in the new database once more: it stops when a right is missing.

FerroEHR's tests do not cover a managed service. Keep the old database until the server has
run on the new one.

### Which of these postures is exercised, and which is not

A recommendation nothing runs is a guess. This is what the suites cover.

Exercised against a real PostgreSQL 19:

- Two runtime credentials serving both domains through the assembled router,
  each of the server's own pools refused every relation of the other domain
  (`app/ferroehr-rest/tests/it/credential_separation.rs`), and the single-DSN
  fallback still serving both.
- All four domain roles refused every relation in the domain they do not own,
  enumerated from `information_schema` rather than from a written list
  (`app/ferroehr/tests/it/pseudonymisation_boundary.rs`).
- The boot sequence on separated credentials with `[database] migrate_url`, under
  both `verify` and `apply`, and the single-DSN fallback under both
  (`app/ferroehr/tests/it/schema_preparation_credential.rs`).
- The party domain relocated to a second database, prepared and verified
  there on `[database.party]`, and the
  refusal when the domain's two DSNs reach different databases
  (`app/ferroehr/tests/it/relocated_domain_preparation.rs`).
- The chart's production overlay on three PostgreSQL clusters, one per domain,
  prepared by the migration Job and booting under `production`
  (`scripts/deploy-probe-k8s.sh --production-only`, probes P-K8S-PROD-BOOT and
  P-K8S-PROD-SHARED).
- The four logins on one PostgreSQL server, made by the commands of the book: a
  new installation of `docker-compose.production.yml`, a store of 6.0.0-rc16
  moved to it, and that store restored from its dumps
  (`docker/production-test.sh`), and the same move under the chart (probe
  P-K8S-PROD-LOGINS). Each serving login is refused a change of the schema and
  the other domain's data. The databases of each candidate from
  6.0.0-rc17 to 6.0.0-rc23 move too, and a store made without the roles is refused,
  unchanged, until it has its rights.
- The compose stack's grant boundary read back from the running database by
  `scripts/deploy-probe.sh`, which also records that the stack is
  single-credential by design.

Not exercised by anything, and stated rather than left to inference:

- **Role provisioning on a managed database** where the migrator holds no
  `CREATEROLE` and the roles are created by the manual step above.

Which posture you actually get depends on `[database] migrations`, because the server's
embedded migrations are DDL: a self-migrating deployment necessarily runs as a
role that can execute DDL. The single-container quickstart takes that path: its
DSN authenticates as a non-superuser role that owns the database and is a member
of `ferroehr_migrator`, `ferroehr_clinical` and `ferroehr_party`.

## Applying migrations

`[database] migrations` decides who runs the schema:

- **`apply`** (the default): the server applies its embedded migrations at
  boot. This is what makes a fresh checkout and an empty database work with no
  configuration at all, and it is the right choice for development and for
  small single-tenant deployments. The runtime DSN must be a member of
  `ferroehr_migrator`, so the serving process holds DDL rights for its whole
  life. Least isolation.
- **`verify`:** the server issues **no DDL at all**. At boot it checks that the
  database carries exactly this build's migrations and refuses to start
  otherwise, naming the schema and what is wrong with it. The pools can then
  hold no schema rights at all, which is the least-privilege production
  posture: an application-level SQL flaw can reach rows, never the schema. The
  check itself still reads every schema's bookkeeping, so it runs on
  `[database] migrate_url`; see [which credential prepares the
  schema](#which-credential-prepares-the-schema), and set that key whenever
  `database.url` is a role that holds one domain.

Migrations are **append-only** within a major release line: a released
migration is never edited, because sqlx records a checksum of each applied file
and refuses a database whose recorded checksum no longer matches, so a
corrected schema arrives as a new migration rather than as a change to an old
one. A CI guard fails any pull request that modifies, renames or deletes a
migration a release carries.

With `verify`, something else has to run the migrations first. Use the binary's
own subcommand under the migrator DSN: a CI/CD stage, a one-shot job, or the
Helm chart's pre-install/pre-upgrade hook Job, which
Helm waits on so a failed migration fails the release. It takes its own
`migrations.job.existingSecret` holding the migrator's DSN. By hand:

```shell
FERROEHR__DATABASE__URL='postgres://ferroehr_migrator:***@pg:5432/ferroehr' \
  ferroehr db migrate     # applies; exits when done
FERROEHR__DATABASE__URL='postgres://ferroehr_clinical:***@pg:5432/ferroehr' \
FERROEHR__DATABASE__MIGRATE_URL='postgres://ferroehr_migrator:***@pg:5432/ferroehr' \
  ferroehr db verify      # read-only check; exit 0 iff the schema is current
```

`db verify` splits the same way the boot sequence does, and for the same
reason: the schema state is read on `migrate_url`, while the pseudonymisation
boundary is measured on the runtime DSNs; asking the migrator credential
whether it can reach every domain would answer yes by design and tell you
nothing about the roles that serve requests.

Gate the rollout on the migration step so two server versions never race the
schema. Note the difference in failure shape: a `verify` server refuses to boot
against an unmigrated database (loud, immediate), while an `apply` server that
loses its schema later stays up and reports readiness `DOWN`, the warning
below.

> [!WARNING]
> **Migration is a boot step, and nothing re-runs it.** A running instance whose
> database is replaced, wiped, or reachable-but-empty does not migrate. It reports
>
> ```json
> {"state":"down","phase":"serving","indicators":[{"name":"db","state":"up"},
>  {"name":"migrations","state":"down"}]}
> ```
>
> on `/health/readiness` (`503`), with the detail `core schema tables missing
> (migrations not applied)` on `/management/health`, leaves the load balancer's rotation, and keeps
> passing liveness (correctly, since the process is healthy) so nothing restarts
> it. Under Kubernetes that is a Deployment sitting at `0/N` ready with no error
> after the first one.
>
> The readiness check re-tests the schema on **every probe**, so recovery does not
> require a restart *of that instance*: it goes back to `UP` within one probe
> interval of the schema existing, whoever created it. What needs a restart is the
> case where the only thing that would migrate is the instance itself: then
> `kubectl rollout restart deploy/ferroehr` (or a migration job) is the remedy.
>
> For the out-of-band flow this means: the migration step must **complete before**
> the first instance starts, or that instance sits unready until the schema
> appears, harmless but confusing, and it delays the rollout rather than failing
> it. Gate the rollout on the migration job.

### Planner statistics

`node`, `version` and `vo_attestation` are partitioned by storage tier in both
stores, and PostgreSQL estimates a join over them from the statistics of the
partitioned table itself. Autovacuum analyzes the partitions and never the
partitioned table (PostgreSQL 19, Updating Planner Statistics). Autovacuum
also analyzes a table only once its changed rows pass
`autovacuum_analyze_threshold` plus `autovacuum_analyze_scale_factor` of its
rows, and only when it next visits the database, once every
`autovacuum_naptime` (The Autovacuum Daemon). So the queries right after a
bulk load plan on the statistics of before it, and PostgreSQL asks for an
`ANALYZE` after one (Populating a Database, Run ANALYZE Afterwards).
FerroEHR runs `ANALYZE ONLY` itself on the partitioned tables, on every table
whose changed rows passed the point at which autovacuum would analyze it,
and on `ehr` while autovacuum has never analyzed it:

- after it applies the migrations, as the migration credential;
- at boot, again 1, 5 and 15 minutes later, and then every hour, as each
  store's serving role, so a server that starts on an empty or young store
  has its parents' statistics within minutes of its first writes;
- a second after this server has committed its 64th, 256th, 1024th, 4096th and
  16384th version since it started, on the tables those writes moved past
  autovacuum's point, so a new store plans its first queries on what it holds.

After `ferroehr load` loads an archive and after `scaleseed seed` seeds a store,
it analyzes every table of the stores written.

Between those, rows committed one request at a time are left to autovacuum,
which analyzes them within about a minute of passing that point.

Without these statistics an AQL `CONTAINS` can read every COMPOSITION's
nodes. `ANALYZE` needs the `MAINTAIN` privilege on the table, and the
migrations grant it to `ferroehr_clinical` on every table of `clinical` and
to `ferroehr_party` on every table of `party`, the migration bookkeeping
aside. When a serving
role still lacks it, for example because the roles were absent when the
migrations ran, the hourly refresh logs a warning naming the tables it could
not analyze. Grant the role `MAINTAIN` on those tables, or run `ANALYZE`
from a scheduled job as the migration role.

### Recovering a partially wiped database

A wipe that removes *some* of the server's schemas is not a fresh start, and the
server cannot tell it from one.

The server owns four schemas: `ext`, `clinical`, `party` and `audit`.
A fresh start drops all four. Each domain's cold archival tier is a **partition**
of the relation it archives, inside that domain's own schema, so a
`DROP SCHEMA clinical CASCADE` takes the archived rows with the live ones. There
is no separate mirror schema left to survive a wipe of the tier it mirrors.

Dropping some of the schemas is not a supported reset, because they are not
independent. `ext` holds the helper functions the `clinical` and `party`
relations depend on, so `DROP SCHEMA ext CASCADE` drops them with it, and those
sets, still recorded as applied, never recreate them. The next boot rebuilds
the dropped schemas, and its
migration check reads each set's bookkeeping only, so it passes over a database
that has lost those guarantees.

The server refuses a database that a version before 6 made, in one sentence, and
changes nothing in it: version 6 needs a new, empty database.

> [!TIP]
> When you wipe a FerroEHR database deliberately, drop the **database**, not a
> schema. `DROP DATABASE` cannot leave half a repository behind, and it is the
> only wipe with no partial-state failure mode. `ferroehr db erase` drops all
> four schemas of a database in one transaction, for taking an instance out of
> service ([Decommissioning](operations-decommissioning.md)).

## Backup and point-in-time recovery

Enable WAL archiving and point-in-time recovery from day one (pgBackRest or a
managed PITR), because a CDR's data is not reconstructible. Clinical and audit
tables are never `UNLOGGED`. Test your restore, not just your backup.

### Dump each domain separately

A logical backup is where the two pseudonymisation domains are easiest to
re-join by accident. One `pg_dump` of the whole database produces a single file
holding the pseudonymised clinical record beside the identities of its
subjects, and whoever can read that file can re-identify every record in it,
which is the separation the schema split and the database roles exist to
maintain. **Two domains, two dumps**, into targets with different access
control.

**How many dumps, by DSN layout.** The number of dumps follows the domains, not
the databases: co-located, the three domains share one database and are dumped
`--schema` by `--schema` as below; relocated, each database is dumped for the
domains that live in it. What never changes is that the clinical record and the
identities land in two different artefacts with two different audiences. `ferroehr config check` prints the resolved layout, which is the
list a backup runbook is written from. The audit repository travels with the
clinical dump while it shares that database (`--schema=audit` below) and needs a
dump of its own once `[database.audit]` names another one. On Kubernetes that
third dump is not yours to schedule: the chart renders a `backup.audit`
CronJob as soon as `database.audit` carries a Secret of its own, and drops
`--schema=audit` from the clinical job in the same render.

```bash
# The clinical domain
pg_dump --dbname="$CLINICAL_DSN" --format=custom --no-owner \
  --schema=clinical --schema=clinical_door --schema=ext --schema=audit \
  --file=/backups/clinical/clinical-$(date -u +%Y%m%dT%H%M%SZ).dump

# The identities, into a different directory, owned by a different group
pg_dump --dbname="$PARTY_DSN" --format=custom --no-owner \
  --schema=party --schema=party_door \
  --file=/backups/party/party-$(date -u +%Y%m%dT%H%M%SZ).dump

# The audit trail, ONLY when [database.audit] names a database of its own —
# co-located it is in the clinical dump above, and dumping it twice is a second
# copy of who read what
pg_dump --dbname="$AUDIT_DSN" --format=custom --no-owner \
  --schema=audit \
  --file=/backups/audit/audit-$(date -u +%Y%m%dT%H%M%SZ).dump
```

`clinical_door` and `party_door` hold the functions and the one view one domain may use of the other, and
no data. The server does not start without them, so each goes with its own domain.

Which EHR belongs to which subject is the EHR's own `EHR_STATUS.subject`, so
it travels in the clinical dump.

The dumps ship as jobs. An installation with `docker-compose.production.yml` has [commands of
its own](installation/compose-production.md#back-up-and-restore). In the quickstart they are the opt-in `backup` profile, together
with the patient index and the key its identifiers are sealed under:

<!-- smoke:backup -->
```shell
export FERROEHR_BACKUP_USER="$(id -u):$(id -g)"
mkdir -p backups/clinical backups/party backups/ferropix backups/ferropix-key
docker compose --profile backup run --rm ferroehr-backup-clinical
docker compose --profile backup run --rm ferroehr-backup-party
docker compose --profile backup run --rm ferropix-backup
docker compose --profile backup run --rm ferropix-backup-key
```

**The index comes last.** An EHR names its patient by the pseudonym
[FerroPIX](https://ferropix.eu/docs/) made, and by nothing else. An index saved
after the record knows every patient of that record; one saved before it does
not ([Restoring](#restoring)). Keep the key away from the dumps: whoever holds
both reads every identifier of the index. A new key is made only by a rotation, so
one copy of it lasts until then.

Set `FERROEHR_BACKUP_CLINICAL_DIR`, `FERROEHR_BACKUP_PARTY_DIR`,
`FERROEHR_BACKUP_FERROPIX_DIR` and `FERROEHR_BACKUP_FERROPIX_KEY_DIR` to the four
targets; they default to the directories above.
With `FERROEHR_BACKUP_USER` the files land owned by you. Left unset, the job runs
as root inside the container and
keeps one capability, `DAC_OVERRIDE`, because that is what writing a directory
it does not own actually requires: the container drops every other capability,
and without this one uid 0 is just another user against your directory's
permission bits. Everything else stays off: no privilege escalation, read-only
root filesystem.
Under Kubernetes the chart renders one `CronJob` per domain; see the chart's
`backup` values.

> [!WARNING]
> **A backup credential is not the application role.** Each domain's runtime
> role is revoked from the other domains, which is the pseudonymisation
> boundary doing its job, so a dump taken through one of them is silently
> partial rather than refused. Give each backup job its own role, read-only on
> its own domain and nothing else.

Two further properties are yours to arrange, because no configuration file can
enforce them: the two targets carry **different** access control, and the
credential each job uses reaches **one** domain. Give the demographic job the demographic
DSN once you run two ([Deploying](installation/kubernetes.md)); with a single
credential you have separated the artefacts but not the authority to produce
them.

> [!NOTE]
> Point-in-time recovery stays instance-wide. All the domains live in one
> cluster, so a WAL archive covers them together and a recovery target restores
> them together. The separation this section is about is the logical dump.

### Restoring

A restore is tried before it is needed. CI runs the commands below as they
stand, with the files of a release: it gives two patients a record, throws the
machine away and restores in an empty directory. They are written for the
Compose stack; on your own servers the same steps hold with your own host names
and credentials.

**What you need**

- the four dumps and the key: `clinical`, `party`, `ferropix` and `data-key`
- the configuration of all products as it was: the same
  [`system_id`](installation/config-server.md#system_id-the-data-authoring-identity),
  the same `[privacy] subject_namespaces`, and the versions that wrote the
  dumps
- FerroEHR's signing key and its passphrase, when `[record.signing]` signs
- the object store, when multimedia is kept outside the database
- the [journal of withdrawals](#with-a-journal-of-withdrawals) from its own disk, and its
  key, when `[recovery]` is set

> [!WARNING]
> **The patient index must not be older than the record.** An EHR names its
> patient by a pseudonym alone. An index saved before a patient was registered
> does not know that pseudonym, and when the patient is registered again it makes
> a new one. The old record then stays behind without its patient, and the
> patient gets a second one. An index that is *newer* than the record does no
> harm here: it knows patients who have no record yet. That is why the backup
> saves the index last.

> [!WARNING]
> **Stop every FerroEHR server before a restore, and start them after it**, whether you
> restore a dump, a snapshot of the volume or a moment from the write-ahead log. A
> running server keeps copies of what it read: who may sign in, what each person may do,
> and the numbers of the search tokens it wrote. After a restore those copies belong to a
> database that is no longer there.

**1. The key of the index**, before FerroPIX starts for the first time. A start
without it makes a new key, and FerroPIX refuses a store that was sealed under
another one:

<!-- smoke:restore-key -->
```shell
docker compose run --rm -T --entrypoint sh ferropix-key \
  -c 'umask 077; cat > /key/data-key; chown 65532:65532 /key/data-key' < backups/ferropix-key/data-key
```

**2. The databases.** A new database holds the empty schemas the image made, which
the dumps bring themselves. The first command removes them, and refuses when one is
not empty, so it cannot harm a database in use. The clinical dump goes first: it
carries the `ext` schema, whose helper functions the other domain depends on.
`--exit-on-error` matters: without it `pg_restore` goes on after a failed statement,
and a table can come back with its rows and without a key. `identity-issuer` starts
beside the databases because it holds the network that FerroEHR's containers share
in this stack; nothing signs in yet:

<!-- smoke:restore-databases -->
```shell
docker compose up --wait ferroehr-postgres ferropix-postgres identity-issuer
docker compose exec -T ferroehr-postgres psql --username=postgres --dbname=ferroehr -v ON_ERROR_STOP=1 \
  -c "DROP SCHEMA IF EXISTS clinical, ext, audit, party"
docker compose exec -T ferroehr-postgres pg_restore --username=postgres --dbname=ferroehr \
  --no-owner --role=ferroehr --exit-on-error \
  < "$(ls backups/clinical/clinical-*.dump | tail -n 1)"
docker compose exec -T ferroehr-postgres pg_restore --username=postgres --dbname=ferroehr \
  --no-owner --role=ferroehr --exit-on-error \
  < "$(ls backups/party/party-*.dump | tail -n 1)"
docker compose exec -T ferropix-postgres pg_restore --username=postgres --dbname=ferropix \
  --no-owner --role=ferropix --exit-on-error \
  < "$(ls backups/ferropix/ferropix-*.dump | tail -n 1)"
```

**3. The comparison.** This lists each pseudonym a record names and the index
does not know. It has to print nothing before anybody is let in:

<!-- smoke:restore-compare -->
```shell
docker compose exec -T ferroehr-postgres psql --username=postgres --dbname=ferroehr -tA \
  -c "SELECT subject_id FROM clinical.ehr WHERE subject_namespace = 'urn:oid:2.999.7.1'" | LC_ALL=C sort > record.txt
docker compose exec -T ferropix-postgres psql --username=postgres --dbname=ferropix -tA \
  -c "SELECT value FROM pix.pseudonym" | LC_ALL=C sort > index.txt
LC_ALL=C comm -23 record.txt index.txt | tee missing.txt
```

`urn:oid:2.999.7.1` is the quickstart's pseudonym namespace; yours is
[`pixm.assigning_authority`](installation/config-integrations.md).

When it prints a pseudonym, stop. This says who the patient is, from the
identifiers FerroEHR's own party store holds beside the pseudonym:

<!-- smoke:restore-lost -->
```shell
docker compose exec -T ferroehr-postgres psql --username=postgres --dbname=ferroehr -tA -F ' ' -c "
  SELECT DISTINCT r.subject_id, i.x ->> 'issuer', i.x ->> 'id'
  FROM party.binding_record_subject r
  JOIN party.vo_head h ON h.vo_id = r.holder_id
  JOIN party.version v ON v.tier = h.tier AND v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version
  CROSS JOIN LATERAL jsonb_path_query(v.body::jsonb, '\$.details.** ? (@._type == \"DV_IDENTIFIER\")') AS i (x)
  WHERE i.x ->> 'id' <> r.subject_id" | { grep -F -f missing.txt || true; }
```

- Let no system feed the index and register nobody: each new registration can
  give a patient a second record.
- Restore a newer backup of the index, or its write-ahead log up to a moment
  after the record.
- When there is none, keep the list. FerroPIX cannot give a patient the old
  pseudonym back today
  ([FerroPIX #1280](https://github.com/FerroHEALTH/FerroPIX/issues/1280)). A
  pseudonym the second command does not name has no `PERSON` in the party store,
  and only somebody who recognises the record can say whose it is.

**4. The check.** `ferroehr db verify` issues no DDL. It checks that the database
carries exactly this build's migrations, **all four sets**, so a restore that
skipped a domain is refused by name, that the functions of the two door schemas are
there, and that no runtime role can read across the
domain boundary: a database whose grants came back wrong is one where the
clinical role can read the identities. The server runs the same check at boot
and refuses to start from such a database. It reads no constraint, which is what
`--exit-on-error` is for. The check needs PostgreSQL alone, and `--no-deps` keeps
Compose from starting the patient index and the rest of the stack for it. A dump of
an earlier release is refused as older than this build: run `db migrate` first, as
[below](#a-dump-without-the-two-door-schemas):

<!-- smoke:restore-verify -->
```shell
docker compose run --rm --no-deps ferroehr db verify
```

**5. What was withdrawn since the backup.** With a
[journal](#with-a-journal-of-withdrawals) the server does not start before that is in force
again: do its steps now and come back. Without one, ask your
[audit repository](#without-a-journal-from-the-audit-repository) now, and do each act again
after the start.

**6. The start**, with fresh planner statistics:

<!-- smoke:restore-start -->
```shell
docker compose exec -T ferroehr-postgres vacuumdb --username=postgres --dbname=ferroehr --analyze-only
docker compose exec -T ferropix-postgres vacuumdb --username=postgres --dbname=ferropix --analyze-only
docker compose up --wait
```

A restored store voids every access fence raised before it, and that is safe: a fence
stops a write that was decided before somebody's access ended, and no such write outlives
the machine it ran on.

**7. Whose each record is**, when an identity feed is on. A steward can have taken two
patients apart after the backup, and the restored store has lost that message: a record
then opens for a patient it is not of. Before you let people in, have an administrator of
FerroPIX send the pseudonyms again, with `POST /operator/pseudonym-domains/{id}/send`.
`ferroehr pmir read-back` does not do it, since the answer it reads names no pseudonym.
Wait until `ferroehr pmir list --operator <name>` shows no refused message, and read under
`records_in_doubt` [what waits for a
person](installation/config-integrations.md#a-record-in-doubt).

Then find a patient by the hospital's own number and open the record, its results
and its access log, before you let people in.

#### When a server kept running through a restore

From 6.0.0 on the server notices it for the search tokens of the audit records: the numbers
it remembers count only for the database server start and the token table it learned them
from, so its first write after the restore looks them up again. A release candidate of
6.0.0 did not. When one kept running, an audit record it wrote after the restore can be
filed under search tokens of another record.

- **The record is right.** Its content, its time and its place in the chain are what
  happened, and `ferroehr access-log verify` and `ferroehr audit-chain verify` report
  nothing, because they do not compare a record with its tokens.
- **A search can miss it, or list it where it does not belong**, when the query uses
  `address`, `type`, `subtype`, `entity-type`, `entity-role`, `source.identifier`,
  `patient.identifier`, `agent.identifier` or `entity.identifier`.
- **The tokens of a written record cannot be made again.** The audit tables take no
  change to a record, and no command files one anew. For the time from the restore until
  that server was restarted, search by `date`, `patient`, `agent`, `entity`, `action` and
  `outcome`, which read the record's own columns, and read the rest in the documents the
  search returns.
- **Restart every server that kept running.** A server started after the restore files
  each record it writes correctly.

#### A dump without the two door schemas

The dump commands of 6.0.0-rc16 and earlier leave two schemas out, `clinical_door`
and `party_door`, and FerroEHR does not start on a database without them. **The
data of such a dump is whole:** the two hold no rows. `pg_restore
--list` on a dump shows whether it names them.

With FerroEHR 6.0.0-rc17 or later, restore as above, and run this between steps 2
and 4. It opens both doors again, and it brings the schema of a dump of any earlier
release up to this one:

<!-- smoke:restore-doors -->
```shell
docker compose run --rm --no-deps ferroehr db migrate
```

With 6.0.0-rc16 or earlier, let the server prepare the new, empty database before
step 2. The second command then takes the empty tables away and leaves the doors.
It refuses a database that holds a record:

<!-- smoke:restore-doors-same-release -->
```shell
docker compose up --wait ferroehr-postgres ferropix-postgres identity-issuer
docker compose run --rm --no-deps ferroehr db migrate
docker compose exec -T ferroehr-postgres psql --username=postgres --dbname=ferroehr -v ON_ERROR_STOP=1 <<'SQL'
DO $$ BEGIN
  IF EXISTS (SELECT FROM clinical.ehr) OR EXISTS (SELECT FROM party.vo_head) THEN
    RAISE EXCEPTION 'this database holds records';
  END IF;
  DROP SCHEMA clinical, ext, audit, party CASCADE;
END $$;
SQL
```

A dump script of your own that names schemas needs `--schema=clinical_door` beside
`clinical` and `--schema=party_door` beside `party`.

#### With FerroSMART

FerroSMART's database holds the registered apps, the consents and the logins, and
its keys are files. The database names the key it signs with, so the two belong
together. In the Compose stack with the FerroSMART overlay:

<!-- smoke:backup-logins -->
```shell
export FERROEHR_BACKUP_USER="$(id -u):$(id -g)"
export COMPOSE_FILE=docker-compose.yml:docker-compose.ferrosmart.yml:docker-compose.ferrosmart-keycloak.yml
mkdir -p backups/ferrosmart
docker compose --profile backup run --rm ferrosmart-backup
cp -R secrets/ferrosmart backups/ferrosmart-keys
```

Keep `ferrosmart-keys` apart from the dump. On the clean machine, before FerroSMART
starts:

<!-- smoke:restore-logins -->
```shell
export COMPOSE_FILE=docker-compose.yml:docker-compose.ferrosmart.yml:docker-compose.ferrosmart-keycloak.yml
mkdir -p secrets
cp -R backups/ferrosmart-keys secrets/ferrosmart
docker compose up --wait ferrosmart-postgres
docker compose exec -T ferrosmart-postgres pg_restore --username=ferrosmart --dbname=ferrosmart \
  --no-owner --exit-on-error \
  < "$(ls backups/ferrosmart/ferrosmart-*.dump | tail -n 1)"
docker compose exec -T ferrosmart-postgres psql --username=ferrosmart --dbname=ferrosmart \
  -v ON_ERROR_STOP=1 -c "DELETE FROM authorization_grant" -c "DELETE FROM consent"
docker compose up --wait ferrosmart ferrosmart-keycloak
```

An older copy makes access valid again that was withdrawn after it. The two
deletions end that: everybody logs in again, and each app asks for consent again.
They do not cover the apps themselves. One that was disabled, removed or given a new
secret after the backup is back in its old state, so look through them before you let
people in. An access token issued earlier stays valid until it ends, at most one hour,
at a server that checks its signature alone.

#### What was withdrawn is back

A restore brings back what was withdrawn after its backup: a record you erased for a
patient (GDPR Art. 17), a restriction, an opt-out, an access that had ended. None of
these ends with a restore, so each has to be in force again before you let people in.

#### With a journal of withdrawals

With a journal the server puts all of it back, and serves nobody before that is done.
Set it up long before you need it. In the Compose stack, `FERROEHR_JOURNAL_DIR` is a
directory on another disk than the database, by its full path:

<!-- smoke:journal -->
```shell
mkdir -p "$FERROEHR_JOURNAL_DIR"
echo "FERROEHR_JOURNAL_DIR=$FERROEHR_JOURNAL_DIR" >> .env
(umask 027; openssl rand -base64 32 > journal-key)
cat > docker-compose.override.yml <<'YAML'
services:
  ferroehr:
    environment:
      FERROEHR__RECOVERY__JOURNAL_DIR: /journal
      FERROEHR__RECOVERY__KEY_FILE: /journal-key
      FERROEHR__RECOVERY__KEEP_DAYS: "90"
    volumes:
      - ${FERROEHR_JOURNAL_DIR:?}:/journal
      - ./journal-key:/journal-key:ro
YAML
```

The server runs as user 65532. This gives it the directory and the key:

<!-- smoke:journal-owner -->
```shell
export "$(grep '^FERROEHR_JOURNAL_DIR=' .env)"
docker compose run --rm --no-deps -T -v "$FERROEHR_JOURNAL_DIR:/journal" -v "$PWD/journal-key:/journal-key" \
  --entrypoint sh ferroehr-postgres -c 'chown 65532:65532 /journal && chgrp 65532 /journal-key'
```

Then somebody says that this database was not restored, which the server cannot tell from a
database that holds records already. On a new installation it has nothing to accept and
changes nothing:

<!-- smoke:journal-begin -->
```shell
docker compose run --rm --no-deps -T ferroehr recovery accept-gap --apply --operator "$(id -un)"
```

It prints for each store from when nothing says what was withdrawn, begins the journal, and
the audit trail keeps who accepted that. **Do not run it on a restored database** before you
asked the [audit repository](#without-a-journal-from-the-audit-repository): what was withdrawn
after its backup is in no line of the new journal. Without `--apply` it changes nothing.

Then `docker compose up --wait` starts the server with it. On your own servers it is a
table of `ferroehr.toml`:

```toml
[recovery]
journal_dir = "/srv/ferroehr-journal"
key_file = "/run/secrets/journal-key"
keep_days = 90
```

- **`journal_dir`** is on another disk than the database. On the same disk it is lost
  together with the database and protects nothing, and the server cannot see that. Every
  server process of one database uses the same directory, and each database has one of its
  own. The directory has to exist, and its file system has to support hard links.
- **`key_file`** holds 32 random bytes in base64. Keep a copy outside the database and
  outside its backups. Without the key the journal says how many acts there were and when,
  and not which.
- **`keep_days`** is how long you keep your oldest backup. Older lines go.

Do not restore the journal from a backup of the same night as the database: the newest
state of the directory is what the replay needs. [Under
Kubernetes](installation/kubernetes.md#the-journal-of-withdrawals) it is a volume claim of
its own.

The journal holds one line for each EHR and each person, organisation, system, role, group or
relationship something was withdrawn on, and the line says what it gives access to now. What was
erased has a line that says so and nothing else. A document that was erased with the EHR it had
been moved to has a line of its own, and a patient of the identity feed whose person was erased
has one under a digest of the Registry's id, which is not the id itself. Of the others:

- **an EHR:** its restrictions with their grounds, the holds on a result that have not run out,
  the objection to research, the two flags of
  the `EHR_STATUS`, the access settings, and the subject only once somebody changed it,
  and each document that was moved out of it, with the EHR it went to and the version it is there,
  until that EHR is erased. A new line removes the sealed content of the one it replaces, so after
  that only copies of the journal directory hold both: keep none longer than `keep_days`;
- **a person:** the lifecycle state, the template, the identifiers that bind a login, a client,
  a patient or a record, the ids of their roles, and the relationships that carry an access.
  No name, no birth date, no address and no other number;
- **any other party:** what it says, without its contacts, and of a role without its details.
  An organisation and a system keep their `identities`, which can hold a client id.

All of that is sealed under the key. Without the key the files say how many lines there were,
when, and which of them are about one object. Each content is filled up to a multiple of 2048
bytes, so its size does not tell an erasure. The journal holds no clinical content, and of a
choice that was changed only the newest.
The id of an erased record stays until `keep_days`, as long as a backup can bring that record
back (GDPR Art. 17(3)(b) and 5(2)).

**Each version of a party that changes who may do what is in it**: another login or client id,
a role that is taken off or changed, a party that is set inactive, active again, deleted or
erased, a membership or a representation that ends. A change of a name is not.

**To change the key**, after a leak for example: stop the server, move the directory away, put
the new key in `key_file`, and run `recovery accept-gap --apply` as above. The new journal
begins with what the database still names. Remove the old directory with the oldest
backup that needs it.

**When you take `[recovery]` out**, the server does not start, and no command that changes or
exports a record works on the database, except `party-binding grant`: it knows that a journal is kept, and a restored one would be served without a word.
Put the table back, or say by name that no journal is kept any more, with the same command as
above: `recovery accept-gap --apply`. The audit trail keeps who said it, and the notes go.
Before a journal begins again the server asks for a word again.
When you did this by mistake on a restored database, put the table and the journal back: the
replay still works. Nothing noted what was done in the meantime, so it does the erasures and
leaves every other act that differs to you (`no_notes_kept` in the plan).

**An act is answered when it is in force, and copied to the journal within a second. When
the database's disk is lost in that second, that act is lost from both.** A directory that
stops answering, as one on a network volume can, is noticed within 16 seconds: a call that does
not return within five is given up. What was answered in that time is in force and waits in the
database, and is lost only when that disk is lost before the journal is back. A volume that is
slow and answers refuses nothing: the acts wait longer, and `withdrawal_journal_waiting` counts
them.

#### When the journal cannot be written or does not answer

**Somebody must be kept out of a record now.** Do not wait for the volume:

1. End the other person's access at once: set the person inactive, or end the role, the
   membership or the representation that gives the access. This is never refused.
2. When it has to be the restriction itself, or a stricter rule, give every server a new
   directory. It takes minutes. Stop every server of this database. Point `journal_dir` of each
   to one new, empty directory on another volume. Run `recovery accept-gap --apply` as
   [above](#with-a-journal-of-withdrawals), start the servers, and send the restriction again.
   Keep the old directory as long as you keep a backup of before.

**Refused with `503` and a `Retry-After`.** Nothing is changed: what was asked for is not in
force, and the answer says so.

- the erasure of an EHR;
- a restriction of processing, and a hold a professional places on a result;
- an objection to research, and also the end of an objection;
- every change of the access settings of an EHR, such as an opt-out, and also one that takes an
  opt-out back;
- a move of a document out of an EHR, and also its way back;
- every change of an `EHR_STATUS` to `is_queryable`, `is_modifiable` or the subject, and also one
  that corrects a wrong subject;
- every new version of the access policy and of a policy register, and also a stricter one.

**Done as always**, and the line in the journal follows. When the database is lost before that,
the restored one has back what was ended, until you end it again.

- the end of a person's access, and every other change of a party;
- the erasure of a party, which is in force and waits for its line;
- the lift of a restriction, and the release of a hold on a result;
- a hold that comes with its document by category, and every other commit and read.

**What tells you:** the health indicator `withdrawal_journal` reads `DEGRADED` with how many acts
wait and since when the oldest does. The log repeats `the journal of withdrawals cannot be
written` with the same and the path, after each attempt. The gauge
`withdrawal_journal_unwritable` is 1, by `store`. The alert `WithdrawalJournalUnwritable` in
`docker/observability/alerts.yml` reads it.

Once the directory can be written again the server copies what waits by itself, and takes new
acts again. No restart is needed. **A server that starts while the directory does not answer
stops after a few seconds** with `the journal of withdrawals does not answer`: it cannot tell
whether its database was restored, so it serves nobody. Started again once the directory answers,
it serves. A server that was running goes on: do not restart it to repair this. When you cannot
wait for the volume, a new directory brings a server up without it.

**When the volume stays away,** the acts that wait are in the database and in every backup made
since. Do not leave it so for days:

1. Stop every server and give `journal_dir` a new volume, the same one for each.
2. When the old directory can still be read somewhere, copy it whole to the new volume and
   start the servers. They copy what waits.
3. When it cannot, leave the new directory empty and run `recovery accept-gap --apply` as
   [above](#with-a-journal-of-withdrawals), then start the servers. The new journal begins with
   everything the database still names, and that includes every act that waited.
4. Do again what was answered `503` in the meantime: the server did none of it.

#### Damage, and a restore

The server also reads every line once a day. When one is damaged the
indicator says so, and nothing is refused: put a whole copy back while you have one.

**After a restore**, with the databases of step 2 back, put the journal and the key it was
written with in their place. On a new machine, bring `docker-compose.override.yml` and `.env`
as well, and give the server the key again with the second command
[above](#with-a-journal-of-withdrawals). A server you start now says that this database was restored, and stops. That is
right, and it may go on trying: it serves nobody.

First print how much is owed. This changes nothing, and names nobody:

<!-- smoke:restore-journal-plan -->
```shell
docker compose run --rm --no-deps -T ferroehr recovery replay --journal --operator "$(id -un)"
```

Then do it, with `DIGEST` the `digest` of that plan:

<!-- smoke:restore-journal-apply -->
```shell
docker compose run --rm --no-deps -T ferroehr recovery replay --journal --operator "$(id -un)" --apply "$DIGEST"
```

**Exit code 0 says that everything the journal holds is in force: go on with step 6, the
start.** The last lines say at which moment the journal ends. When the server ran after that
moment, the directory is an older copy: look for the newest one first. When it was
cut off, or an act failed, print the plan again and apply that one: what is done is not done
twice.

Of a person's logins, client ids and roles the journal only takes away. One that somebody was
given after the backup is lost with everything else of that time: let the identity system
synchronise, or give it again. A login that was changed is changed again.

**What was erased stays erased.** The replay erases each EHR, party and document the backup still
holds, also one the backup has under a restriction: that was decided when it was erased first.
An EHR or a party that was made and erased after the backup is not in it, so the replay writes it
in the register of erased records, with the time of its line. An extract and an older dump then do
not bring it back, and the identity feed makes no person for that patient until somebody registers
them. A document that was erased with the record it was moved to has a register of its own, also
when the backup lacks it: an import refuses it, and a load brings its record without its content.

That register holds the id of the document and when it was erased. It names no record, no patient
and no reason. The id is still personal data, as your audit records and an extract elsewhere can
name it too (GDPR Art. 4(5)). It stays so that the erasure can be kept to and shown (Art. 17(3)(b)
and 5(2)), for as long as a dump, a backup or an extract with the document can exist
(Art. 5(1)(e)). The server cannot know when the last of those is gone, so it ends no row by itself.

**A line acts on its own kind of object.** When a caller gave one id to an EHR and to a document,
the line of the one leaves the other alone. The plan says `other_kind` for such a line, and nothing
is left to do for it.

An id has one line. When you erased both the EHR and the document of one id, that line is the
EHR's, and the replay does not erase the document (read in the code, not tried). When your
own list of erasures names one id as an EHR and as a document, look for the document after the replay.

**An EHR you brought back with `--bring-back` can lack a document after a restore.** When the backup
is from before a document was moved into it, the document is in neither record after the replay: the
line of the document says that it was erased. Keep the dump you brought the EHR back from for
`keep_days`. After such a restore, load that dump into an empty server, export the EHR there, and
import the document from the extract.

**A document that belongs to another patient is not erased with the record.** After an undone merge
a document can move on to the patient it belongs to. When the backup is from before that move, it
still stands in the record that was erased later. The line of that record says where the document
went, and the replay puts it there first, under the id it had. Where that record is not in the
backup either, or no line says where the document went, the replay erases nothing of the record. It
[holds the record](#a-record-the-replay-holds) for you.

The relationships of a person, and an organisation, a system, a role, a group or a
relationship of its own, come back as the line has them, also what was given there after the
backup. When the line names a party that was made after the backup, the act fails in every
run, with the part that ends an access: do it by hand, as below. A care relationship that a
new colleague took over is the usual one.

Three things are left to you (`by_hand`): a change of the access policy, since only you know
which version was in force; a party the backup holds as deleted and somebody brought back; and
an EHR or a party on which something was done after the restore, or in the second before the
backup was made. `recovery owed` writes each act that is left, and each that failed, to a file
that you alone can read: its id, its store, and the id of the EHR or the party. `--plan FILE` beside `replay` writes the whole plan so. Remove the file
when you are done: it says whose record was erased or restricted.

```shell
umask 077
docker compose run --rm --no-deps -T ferroehr recovery owed --plan - --operator "$(id -un)" > owed.txt
```

Close them, and the server starts. Let nobody reach it but you until you have done each by
hand:

```shell
cut -f1 owed.txt | docker compose run --rm --no-deps -T ferroehr recovery close --journal \
  --acts - --reason by-hand-next --operator "$(id -un)"
```

### A record the replay holds

The replay ends with `the server can start, and … erased records are held under a restriction`.
Each of these was erased, and the backup has a document in it that is another patient's, or may be:

- the document moved on after the backup, to a patient whose record the backup lacks;
- nothing says where the documents of the record went: the line is of v6.0.0-rc21 or earlier, or the
  list is of the [audit repository](#without-a-journal-from-the-audit-repository). A record is held
  then when the backup has a document in it that a move brought there or was to take away, an undone
  merge of its patient that waits for a decision, or a merge that still stands.

The whole record is under a restriction of processing. Every read, query, extract and the change
feed refuse it or leave it out. **The server starts and serves every other patient.** Until each is
erased again, its health is `DEGRADED` (`withdrawal_journal`), the gauge `withdrawals_held` counts the
records with the alert `ErasedRecordsHeld`. Until its act is closed, the log says so at every start,
and commands that need a database with nothing left wait, `ferroehr dump` among them. An act that is left for any other
reason still keeps the server from starting.

Decide on each, one record at a time:

1. Print the plan with `--plan -`. The act has the record in `object_id` and the documents in
   `documents_of_others`. An empty list means that the server cannot name them: look at every
   document of the record.
2. Close the act with `recovery close --journal --reason by-hand-next`, as above. Before that the
   restriction cannot be lifted. Health, gauge and alert stay until the record is gone, so write down
   its id: `recovery owed` no longer names it. After a replay of the audit repository there is nothing
   to close, and no health, gauge or alert either.
3. Take the record from everybody but you in the access policy, or do the next steps while nobody
   else reaches the server. Then lift the restriction with
   `POST {ext}/admin/restriction/lift`.
4. Read each document that belongs to another patient and write it into their record. Open that
   record first where the backup lacks it.
5. Erase the record again with `DELETE {base}/admin/ehr/{ehr_id}`, and make a backup.

Something done after the restore stays as it is until you close it so: `--reason changed-since`
when it holds, or `by-hand-next` when the line of the journal does. No clock decides it.

**What a test shows, and what only the code says.** A test of FerroEHR restores a backup and
replays the journal for each of these: a backup from before a move, from the middle of one and from
after it, also under a restriction; a document that moved on to another patient; a line of
v6.0.0-rc21; an extract of what was made and erased after the backup, and an extract and a dump with a document
that was; and the identity feed. No test
restores a backup for these, which follow from reading the code. Do this for each that is yours:

- **A document that moved twice before its last record was erased.** Take your own list of what you
  erased, and ask the server for each record and each document of it after the replay. Erase again
  what answers.
- **A newer dump loaded after the replay.** Load none from before an erasure without that list, and
  go through it once more after the load.
- **The images of a moved document,** when you keep images in an object store. Run
  `ferroehr db sweep-blobs --apply` after the replay.
- **A replay that was stopped between two of its steps.** Print the plan and apply it again until the
  command exits with 0.

**Four things no journal line says.** Look at them before you let people in:

- **A merge of two patients that was undone after the backup.** The restore puts it back, and
  what is written about one is shown for the other. With `[pix]` the replay asks for every
  tied patient to be read back from the Patient Identity Registry, and the server undoes such
  a merge again after it started: wait until the health indicator of the feed is up. A decision
  somebody took on a document of an undone merge is lost, and is asked for again. Without
  `[pix]`, undo the merge by hand.
- **A document that was moved out of a record under v6.0.0-rc23 or earlier.** The lines of those
  releases name no move, so a store lost under one of them has the document back and nobody is
  told. [Check by hand](#a-moved-document-that-a-restore-brings-back). The first start of this
  release writes a line for each record with a move, and from then on the replay finds them.
- **An entry that was erased from the access log.** The restore brings it back. Ask the
  [audit repository](#without-a-journal-from-the-audit-repository) for these.
- **A moved document whose record was erased under v6.0.0-rc21 or earlier,** when its move had
  stopped half way, or when the backup is from before the move and that release wrote the last line
  of the journal. Nothing ties the two then. With `[pix]`, wait until the health indicator of the
  feed is up: a merge that was undone after the backup has no review before that. Then look at the
  open reviews of undone merges.

| What the server or the command says | What you do |
|---|---|
| The journal ends before the line this database names, or a line is damaged | After you went back to an older release, see the next row first. Put the newest whole copy of the directory it names back. Without one, move that directory away, keep it, and run `ferroehr recovery accept-gap --apply --operator NAME`. The new journal begins with what the database still names. When the database was restored as well, nothing holds what was withdrawn since the backup: ask the audit repository, as below |
| An older release says that a line is damaged, after a newer one wrote to the journal | The line is whole: an older release cannot read the lines of a newer one. Never run `recovery accept-gap` for this, which gives up a good journal. Start the newer release again, or go back with the backup and the copy of the journal from before the upgrade, [both together](upgrades.md) |
| The plan has `silent_until`, and `--apply` asks for `--accept-gap` | The backup is older than the journal. Look in the audit repository for what was withdrawn between `silent_from` and `silent_until`, as below, and add `--accept-gap` to the command with `--apply` |
| No journal is kept for this database, which holds records | After a restore, ask the audit repository first. Then run `ferroehr recovery accept-gap --apply --operator NAME`, in an empty directory |
| This database keeps a journal and there is no `[recovery]` table | Put the table back, with the journal and the key it had. After a restore on a new machine this is the first thing to look for |
| The journal of withdrawals does not answer | The volume of `journal_dir` hangs. Bring it back, or give the server a [new one](#when-the-journal-cannot-be-written-or-does-not-answer) |
| A sealed part does not open under the key | Give the key the journal was written with. No other makes it readable |

Somebody who removes the newest lines of the journal and restores the database at the same
time leaves no trace here.

#### Without a journal, from the audit repository

**Do each withdrawal again before you let people in.** A record that was
erased may not live on because of a restore.

FerroEHR's own log of these acts is in the database you lost. An external audit
repository has them, when you run one ([Sinks](audit.md#sinks)): it receives a
record of each act as it happens.

**First, before step 6, ask the repository.** The restored server writes to the same
repository under the same name as soon as it starts. `SINCE` is a moment before the
oldest of your dumps, `REPOSITORY` the FHIR address, and `SOURCE` your
[`[audit] source_id`](audit.md), which is the `system_id` when you set none. Write the
`Authorization` header of a reader of the repository into the file `repository.header`,
where the process list cannot show it:

<!-- smoke:restore-withdrawn -->
```shell
rm -f withdrawn.json withdrawn.part
install -m 600 /dev/null withdrawn.part
get() { curl --fail-with-body -sS -H @repository.header "$@"; }
ask() { get -G "$REPOSITORY/AuditEvent" --data-urlencode "source.identifier=$SOURCE" \
  --data-urlencode "date=ge$SINCE" "$@"; }
every_page() {
  local page next
  page="$(ask -d outcome=0 -d _count=1000 "$@")" || return 1
  while true; do
    next="$(jq -r 'first(.link[]? | select(.relation == "next").url) // empty' <<< "$page")" || return 1
    jq -c 'del(.link)' <<< "$page" || return 1
    case "$next" in
      "") return 0 ;;
      "$REPOSITORY"[/?]*) page="$(get "$next")" || return 1 ;;
      *) echo "the next page is at another address: $next" >&2; return 1 ;;
    esac
  done
}
newest() {
  local page
  page="$(ask -d _sort=-date -d _count=1)" && jq -c '.entry[]?.resource' <<< "$page"
}
questions() {
  every_page -d action=C,U,D --data-urlencode \
    "entity.identifier=ehr-delete:ehr-wide,ehr-access:ehr-wide,restriction:ehr-wide,research-objection:ehr-wide" &&
    every_page -d "subtype=admin_ehr_delete,admin_party_delete,admin_restrict_processing,admin_lift_restriction,admin_access_log_erase,ehr_access_update" &&
    every_page -d "subtype=role_update,role_delete,group_update,group_delete,party_relationship_update,party_relationship_delete,person_delete,agent_delete,organisation_delete" &&
    every_page -d "subtype=person_update,agent_update,organisation_update,scim_user_delete,scim_user_patch,scim_user_replace,scim_group_delete,scim_group_patch,scim_group_replace" &&
    newest
}
questions > withdrawn.part && mv withdrawn.part withdrawn.json
```

The list, `withdrawn.json`, is there only when every question and every page was
answered. When it is missing, read what `curl` says in `withdrawn.part`. The last
question is for the newest record of the old server.

The `ferroehr recovery` commands below work on the logins the server itself holds. With [four
logins](#move-a-store-to-the-four-logins) those are `ferroehr_clinical` and `ferroehr_party`,
and `ferroehr_verifier` for the look at the migrations. Neither the migrator nor a superuser
is needed.

**Then read the plan.** `LOST_AT` is the moment you lost the old server. When you are
not sure, give a later one, just before you start the restored server: an act from after
`LOST_AT` is listed for you and not done. The command changes nothing:

<!-- smoke:restore-plan -->
```shell
docker compose run --rm --no-deps -T ferroehr recovery replay \
  --since "$SINCE" --lost-at "$LOST_AT" --operator "$(id -un)" < withdrawn.json
```

It names each act with its time, its record in the repository, the id it was about
and its `standing`:

- **`to_do`:** the command can do it again: the erasure of a record or a party, the
  deletion of a role or a relationship, an objection to research or its withdrawal, and
  the lift of a restriction. An erasure is planned only on the very object the record
  names, and only when that object is older than the erasure.
- **`by_hand`:** a person has to, and `to_do` says what. The repository says whose
  opt-out, access setting or restriction it was and when, never what the patient asked
  for. Take that from the request you keep
  ([Legal marks](operations-admin-apis.md#legal-marks-restriction-objection-and-retention)).
  A changed role, group or relationship stands here too, since the change may have ended
  a grant, and so does what was written on the restored server since.
- **`candidate_ehr_id`:** releases before 6.0.0-rc19 named only the patient for an
  erasure of many records at once, an opt-out and an objection. This is the record
  the restored database holds for that patient, when it is older than the act. Look at
  it, and erase it when it is the one. A record without a patient is named by nothing
  there: only a list you kept yourself tells which it was.
- **`already_done`, `not_in_store`, `other_kind`, `closed`:** nothing is left. The first two are read
  from the restored databases each time, never from what an earlier run noted.

Read these before you go on:

- **`attention`:** a record names its server by the `source_id` alone. When a test copy
  with the same `source_id` sends to the same repository, what was erased on the copy
  stands in this plan. Give every copy a `source_id` of its own.
- **`heard_until` and `lost_at`:** nobody can say what was withdrawn between the two.
- **`backup_ends`:** the earliest end of the clinical, the party and the audit store. The
  plan is refused when `SINCE` is later: ask again from the instant it names. When no
  store says where it ends, it is refused too. `--end-unknown` accepts that, and the plan
  then says so under `attention`.
- **`other_changes`:** the changes of persons, organisations and agents, and of the users
  and groups your identity system sends. They are counted and not listed.

**Let the identity system synchronise after every restore**, whatever the count says. A
user it disabled after the backup is active again until it does. An identity system that
sends only what changed has to be told to send everything.

**Then apply that plan**, with `DIGEST` its `digest`. When anything in it has changed
since, nothing is done:

<!-- smoke:restore-apply -->
```shell
docker compose run --rm --no-deps -T ferroehr recovery replay \
  --since "$SINCE" --lost-at "$LOST_AT" --operator "$(id -un)" --apply "$DIGEST" < withdrawn.json
```

**Let people in only when this exits 0.** Until then, start the server where nobody can
reach it but you, do what is left by hand, and close the acts that need nothing more. `ids.txt`
holds the `id` of each, one a line. The audit trail keeps who closed them and why,
and a closing counts for this restore alone. One id
that is no open act of the plan closes none, and the erasure of a record that is still
there closes only as `not-ours`:

```shell
docker compose run --rm --no-deps -T -v "$PWD/ids.txt:/ids.txt:ro" ferroehr recovery close \
  --acts /ids.txt --reason nothing-ended \
  --since "$SINCE" --lost-at "$LOST_AT" --operator "$(id -un)" < withdrawn.json
```

Then read a new plan and apply it. Delete `withdrawn.json` and `repository.header` at the
end: the list names patients by their pseudonyms.

**What was erased can come back here in three ways a journal closes:** a document stays in the
record it was moved from when the backup is from before that move; what was made and erased after the
backup is in no register, so an extract or an older dump brings it back; and the identity feed makes
the person of an erased patient again. Look at your own list of erasures for these.

**What the plan cannot show:** a document that was moved to another
record (the query above does not ask for `admin_record_in_doubt_sort` and `admin_undone_merge_decide`:
see [what to do about each](#a-moved-document-that-a-restore-brings-back)), a record the repository never took (look at
`ferroehr audit-delivery list` on the running server from time to time: a refused
record stands there), a change of the access settings by an imported EHR Extract, a
change of them inside a CONTRIBUTION on a release before 6.0.0-rc20, and a change of the
access policy. The list is not signed: whoever can write to the repository can add an
act to it, so read each line before you apply it.

**A consent withdrawn with a CONTRIBUTION before 6.0.0-rc20 is valid again after the
restore, and the plan has no line for it.** Those releases recorded such a CONTRIBUTION
like any other, without a word that it changed the access settings. What their `PUT`
changed is in the plan. When the lost server ran one of them, list every CONTRIBUTION of
that time, in the shell that still has the functions above:

```shell
every_page -d subtype=contribution_create | jq -r '.entry[]?.resource | [.recorded,
  (.entity[]? | select(.type.code != "XrequestId") | .what.identifier.value // empty)] | @tsv'
```

Each line has the time, the patient or the EHR where the record names one, and the
CONTRIBUTION, which the restored database does not hold when it came after the backup.
Take the patients from before `LOST_AT`, compare their access settings on the restored
server with the requests you keep, and write again what was withdrawn. A line that names
no patient and no EHR tells only the time: look for a request of that moment. It may
also be a CONTRIBUTION of the demographic API, which changes no access settings.

**FerroPIX** keeps its own list of merges, and FerroSMART its own audit records.

> [!WARNING]
> **Without a journal and without an external audit repository nothing outside the lost
> database knows of these acts**, and the only list is the one you keep yourself. Keep a
> [journal](#with-a-journal-of-withdrawals), or recover to the moment of the failure with
> the write-ahead log, which loses none of them.

#### What does not come back

- **Everything after the backup.** Tell the systems that send you documents from
  which moment on they have to send again.
- **Merges between the two dumps.** The index knows a merge the record does not.
  FerroPIX's steward console lists the merges since the backup of the record.
- **The place of each reader of the [change feed](beyond-core/outbox-feed.md).**
  A reader that had gone further than the backup has to start again from the
  restored record.

#### One moment for all of it

Three dumps are three moments. A site that wants the record, the index and the
logins of the *same* moment has two ways.

**Point-in-time recovery** of each database to one moment. For the index any later
moment will do as well, never an earlier one.

**A snapshot of all volumes together** serves better than the dumps when you can
meet every one of these conditions:

- The data and the write-ahead log of all three databases are frozen in one atomic
  step. Snapshots one after another are not one moment. PostgreSQL recovers from
  such a snapshot as it does from a crash
  ([PostgreSQL 19, File System Level Backup](https://www.postgresql.org/docs/19/backup-file.html)).
  A plain copy of the files of a running database is no backup.
- It is restored under the same PostgreSQL major version on the same kind of
  machine.
- It holds the record, the identities and the index together, so whoever reads it
  can name every patient. Encrypt it, let few people open it, and keep FerroPIX's
  key out of it.

Keep the dumps beside it. A snapshot carries a damaged database along unseen, and
another major version cannot read it.

#### Restoring one domain

Restoring only one domain is a supported outcome: a party dump restored on its own
gives a database with identities and no clinical record, which is what a rehearsal
of the identity domain's recovery looks like. The server will not serve from it:
`ferroehr db verify` refuses it for the domains that are missing, which is the
correct answer for a rehearsal target.

#### A moved document that a restore brings back

A document that was [moved out of a record](installation/config-integrations.md#documents-of-another-patient)
after the backup stands in that record again, and the copy in the other patient's record is gone.
That is so when every store is restored, and when the clinical store alone is, beside the party store
that went on.

- **With a [journal of withdrawals](#with-a-journal-of-withdrawals)** the replay finds it. The act
  of that EHR in the plan has it in `documents_back`. Once the plan is applied, and before a server
  takes the store, the record is in doubt: whoever opens it is told, and `ferroehr pmir list` has it
  with `"to_do": "stands-again"`. The replay moves nothing. See
  [what to do about each](installation/config-integrations.md#a-document-that-stands-again-after-a-restore).
- **Without a journal nothing notices it** in a record the patient index has answered. Only a record
  that somebody said to be empty is in doubt again. Check by hand, before a server takes the store.
  Every move since the backup is in the audit repository, and what you do depends on the act:
  - `admin_undone_merge_decide` is of a merge that was undone. Find the merge with
    `ferroehr pmir undone-merges` and decide on its documents again with
    `ferroehr pmir decide MERGE_ID`.
  - `admin_record_in_doubt_sort` has the EHR as its object. Print the record with
    `ferroehr pmir record-in-doubt EHR_ID --operator NAME` and move the documents again with
    `sort-record`. Where it answers that no pseudonym was in question, write the document into the
    other patient's record, read it back, and delete it here.

**Decide on these before you erase a patient.** The erasure of the patient a document had gone to
takes what says so out of the store and out of the line of the other record. The document still
stands there and still waits, and nothing says whose it was.

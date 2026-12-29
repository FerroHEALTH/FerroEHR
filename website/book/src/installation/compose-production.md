# Docker Compose for real data

One machine with FerroEHR, its database and a proxy that ends TLS. The
[quickstart](compose.md) is for trying things out: it runs on one database login,
with passwords everybody knows. This form has a file of its own, and nothing of the
quickstart is in it.

<!-- toc -->

## What you need

- a machine with Docker Compose 2.24 or newer, or Podman with the same Compose
- a name for the server that resolves to the machine, with ports 80 and 443 open to
  the internet, so that Caddy can obtain the certificate
- an identity provider that signs your users in ([Identity
  providers](../identity-providers.md))
- a patient index, such as [FerroPIX](https://ferropix.eu/docs/), which knows the
  pseudonym of each patient. A server without one sets
  [`subject_index = "local"`](config-integrations.md#pixm)

## Install

Make a directory that only you can enter, and fetch two files into it:

<!-- smoke:production-files -->
```shell
chmod 700 .
mkdir -p secrets
curl -fsSLO https://github.com/FerroHEALTH/FerroEHR/releases/latest/download/docker-compose.production.yml
[ -e ferroehr.production.toml ] || curl -fsSLO https://github.com/FerroHEALTH/FerroEHR/releases/latest/download/ferroehr.production.toml
[ -e .env ] || cat > .env <<'ENV'
COMPOSE_FILE=docker-compose.production.yml
FERROEHR_HOST=ehr.example.org
FERROEHR_BIND_HOST=0.0.0.0
ENV
```

A `ferroehr.production.toml` and a `.env` that are there already stay as they are. Add the
three lines above to your `.env` yourself: without `COMPOSE_FILE`, the commands on this page reach the file of the quickstart.

`latest` is the newest full release. For a release candidate, write its tag in the
address, as in `releases/download/v6.0.0-rc19/`, the first that carries these files.

1. In `.env`, write the name of your server.
2. In `ferroehr.production.toml`, replace the examples: the identity provider, the
   healthcare provider and the patient index. Each stands with what it is for.
3. Put the client secret for the patient index in the file
   `secrets/pixm-client-secret`. The server runs as an ordinary user, so the file has
   to be readable (`chmod 644`); the directory around it keeps others out.

Then start it:

<!-- smoke:production-start -->
```shell
docker compose up --wait
```

There is no password to choose. The first start makes one for each database login,
and a certificate for the database. If the first start of a **new** installation is cut off,
the database can be left half made. It holds nothing yet, so run `docker compose down -v` and
start again. Never do that with a store you moved here: it deletes the data.

This shows what the server says about itself:

<!-- smoke:production-check -->
```shell
docker compose exec -T ferroehr /usr/local/bin/ferroehr report --output - | jq .deployment
```

`gaps` names each separation this installation lacks. The server starts only when
each of them stands in `accepts` in your configuration
([`deployment.profile`](configuration.md#deploymentprofile)). The API is at
`https://<your name>/ferroehr/rest/openehr/v1`.

## Who can do what in the database

| Login | What it may do | Who holds it |
|---|---|---|
| `ferroehr_migrator` | owns the schemas and applies the migrations | the service `ferroehr-migrate`, which runs before the server and ends |
| `ferroehr_clinical` | reads and writes the clinical record and the audit trail | the server |
| `ferroehr_party` | reads and writes the identities | the server |
| `ferroehr_verifier` | reads which migrations ran | the server |

So whoever breaks into the server can change no table and switch off no trigger of the
audit trail, and neither login reaches the other's data. The database itself belongs to
the superuser `postgres`, who has no way in from the network. You are that user with
`docker compose exec ferroehr-postgres psql -U postgres -d ferroehr`.

The passwords stand in files on Docker volumes, and each service mounts only its own.
Nothing of them stands in the Compose file, in an environment variable or on a command
line.

The record, the identities and the audit trail share one PostgreSQL server here. That is
the gap `shared_cluster`. To give the identities and the audit trail a server of their
own, set `url_file` in `[database.party]` and `[database.audit]`, and take the gap out of
`accepts` ([Database roles](../database-operations.md#turning-the-schema-split-into-a-role-split)).

Nothing outside this database says what was erased, restricted or opted out of since a
backup. That is the gap `withdrawals_not_kept`. Before real patients, keep the
[journal of withdrawals](../database-operations.md#with-a-journal-of-withdrawals) on another
disk, and take the gap out of `accepts`.

## Move a store of the quickstart

A store that ran on `docker-compose.yml` moves where it stands, and keeps its data.
CI does it with a store of 6.0.0-rc16, and moves the empty databases of 6.0.0-rc17 and
6.0.0-rc18 too. The server is down meanwhile.

Make a [backup](../database-operations.md#dump-each-domain-separately) first, and try it.
Then stop the stack in the directory of the old file. Leave `-v` out, since it deletes
the data:

<!-- smoke:production-stop -->
```shell
docker compose down
```

In the same directory, fetch the files and fill them in, as [above](#install). An `.env` of
the quickstart is kept, so add the three lines to it. To keep the
id the system writes into each record, add the old one to `.env`, which is `localhost` for
the quickstart: `FERROEHR__API__SYSTEM_ID=localhost`. Then start the database alone, make
the four logins in it, and start the rest:

<!-- smoke:production-move -->
```shell
docker compose up --wait ferroehr-postgres
docker compose exec -T ferroehr-postgres ferroehr-db-logins
docker compose up --wait
```

`ferroehr-db-logins` first looks whether each new login can do its work, then hands the
schemas to `ferroehr_migrator` and removes the old login. It does all of it or nothing, and
you can run it again. When it refuses, it says why, and the store is as it was
([Move a store to the four logins](../database-operations.md#move-a-store-to-the-four-logins)). When it is not run, the migration
fails and the server does not start. The patient index of the quickstart is a trial of its
own and does not move: a record names its patient by the pseudonym that index made.

## Back up and restore

The clinical record and the identities go into two files, for two audiences
([why](../database-operations.md#dump-each-domain-separately)):

<!-- smoke:production-backup -->
```shell
mkdir -p backups/clinical backups/party
docker compose exec -T ferroehr-postgres pg_dump --username=postgres --dbname=ferroehr \
  --format=custom --no-owner --strict-names \
  --schema=clinical --schema=clinical_door --schema=ext --schema=audit \
  > "backups/clinical/clinical-$(date -u +%Y%m%dT%H%M%SZ).dump"
docker compose exec -T ferroehr-postgres pg_dump --username=postgres --dbname=ferroehr \
  --format=custom --no-owner --strict-names \
  --schema=party --schema=party_door \
  > "backups/party/party-$(date -u +%Y%m%dT%H%M%SZ).dump"
```

Save the patient index after it, with its own means. On a clean machine, with the files of
[Install](#install) as they were and the dumps beside them. The last command
starts the server, which writes to your audit repository under the same name as before, so
ask that repository for [what was withdrawn](../database-operations.md#what-was-withdrawn-is-back)
first:

<!-- smoke:production-restore -->
```shell
docker compose up --wait ferroehr-postgres
for dump in "$(ls backups/clinical/clinical-*.dump | tail -n 1)" "$(ls backups/party/party-*.dump | tail -n 1)"; do
  docker compose exec -T ferroehr-postgres pg_restore --username=postgres --dbname=ferroehr \
    --no-owner --role=ferroehr_migrator --exit-on-error < "$dump"
done
docker compose exec -T ferroehr-postgres vacuumdb --username=postgres --dbname=ferroehr --analyze-only
docker compose up --wait
```

A dump of a quickstart store names its old login, so restore it with the
[quickstart's file](../database-operations.md#restoring) and move the store afterwards.
[Restoring](../database-operations.md#restoring) also says what to check before you let
people in, and what was withdrawn after the backup and has to be withdrawn again.

## A volume with secrets is lost

`docker compose up` then stops at `ferroehr-db-secrets`, and its log names what is missing:

```shell
docker compose logs ferroehr-db-secrets
```

The store still has the old passwords, so nothing new is made by itself. If you have a copy of
the volumes, put it back. If not, make a new set and give it to the store. No data is touched,
and the server is down meanwhile:

<!-- smoke:production-secrets -->
```shell
docker compose down
docker compose run --rm -T ferroehr-db-secrets --renew
docker compose up --wait ferroehr-postgres
docker compose exec -T ferroehr-postgres ferroehr-db-logins
docker compose up --wait
```

The same commands replace the passwords and the certificate at any time, for instance when
somebody has read them. Your own files under `secrets/` are not part of the set.

## Upgrade

Read [Upgrades](../upgrades.md), make a backup, fetch `docker-compose.production.yml` of the
new release, and run `docker compose up --wait`. The migrations run first, on their own
login, and the server starts after them.

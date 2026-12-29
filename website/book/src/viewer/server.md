# Server

The Server pages, under **Console** in the sidebar, show the CDR as its
management surface reports it. That surface is the CDR's own extension, and
each endpoint answers only when the deployment opts it in and the caller holds
the ADMIN role. The CDR leaves them all off until you open them. Each page then
says which of its endpoints is off, with the lines of `ferroehr.toml` that open
it, and shows what it can read without them:

```toml
[management]
enabled = true

[management.endpoints]
status = "admin_only"
health = "admin_only"
```

With `health` off, the pages read the public `GET /health/readiness`, which
names each check and its state without the detail. A notice on each page names
what a closed endpoint leaves out there, with the lines that open it. A page part whose endpoint
refuses your account shows the refusal with its status while the rest still
show.

## Overview

The overview at `/server` reads the full status (`GET /management/status`),
the readiness with each indicator's detail (`GET /management/health`) and the
build (`GET /management/info`) at once.

- **Production safeguards.** Every separation a production deployment is
  expected to have made. One the CDR reports as not made is **Open**, one the
  configuration accepts by name is **Accepted**, and the rest are **Closed**.
  The open ones come first.
- **Status.** The readiness (*Ready*, *Ready, degraded* or *Not ready*, as on the
  health page), with the CDR's phase, the deployment profile and the ITS-REST
  release it serves.
- **Components.** Each dependency the readiness probe checks, with its state
  and detail. A CDR that is not ready answers `503` and still names them.
- **Build and licence.** The release, the commit, when and with which
  compiler it was built, the openEHR releases it serves, the licence in force
  and the support period of the release.

The viewer reads the management surface at `/management/` on the origin of
`cdr.base_url`. When the CDR serves it on its own listener
(`management.listen`) or under another path (`management.base_path`), name the
whole address in `cdr.management_base_url`, such as
`http://cdr.example.org:9464/management/`. The Helm chart sets it from the
CDR's own configuration.

![The Server overview: the production safeguards with two open, the readiness, each component with its state, and the build](img/server.png)

[The same page in the dark theme](img/server-dark.png)

## Health

The health page at `/server/health` shows whether the CDR answers its public
status, whether it is ready and in which phase, and each dependency its
readiness probe checks (`GET /management/health`) with its state and detail.
A degraded dependency still passes; a dependency that is down makes the CDR
not ready, and the CDR then answers `503` with the same document, which the
page still draws. **Check again** reads both once more.

![The Health page: the CDR answers and is ready, and each dependency has its state and detail](img/server-health.png)

[The same page in the dark theme](img/server-health-dark.png)

## Repository

The repository page at `/server/repository` names the repository's system id,
the version id scheme it gives every version and the deployment profile, from
the redacted effective configuration (`GET /management/env`), and counts what it
holds: EHRs, compositions and parties with AQL counts, and the templates and
stored queries the CDR lists. The counts of EHRs and compositions leave out
every EHR whose `EHR_STATUS.is_queryable` is false.

To an administrator the page also names the commands with which whoever runs the
CDR dumps the repository, loads an archive and compares the two stored copies of
each version ([Storage integrity, dump and load](../storage-admin-apis.md)).

![The Repository page: the system id and version id scheme, what the repository holds in numbers, and the commands that dump, load and check it](img/server-repository.png)

[The same page in the dark theme](img/server-repository-dark.png)

## API and SMART

The API and SMART page at `/server/api` lists the interfaces the CDR serves,
with the openEHR releases its build names (`GET /management/info`) and the
paths they are at. With `cdr.public_base_url` set, it links the CDR's OpenAPI
document at that address.
Below them it shows the SMART discovery document
(`GET /.well-known/smart-configuration`, SMART App Launch 2.2.0): the issuer,
the grant types, the PKCE methods, the scopes and the capabilities.

![The API and SMART page: the interfaces with their version and path, and the SMART discovery document](img/server-api.png)

[The same page in the dark theme](img/server-api-dark.png)

## Metrics

The metrics page at `/server/metrics` shows the values the CDR exports on its
management surface now (`GET /management/metrics` and
`/management/metrics/{name}`). The requests, the server errors and the
slowest routes come from the request duration histogram since the CDR
started, each route's p50 and p95 read from its buckets. A quantile past the
last bound of the buckets is written as more than that bound. Every gauge
follows with its labels and value. The page names the path your
metrics stack scrapes for the series over time (`GET /management/prometheus`).
It is no link, because the management surface is usually not public.

![The Metrics page: the requests and errors since the CDR started, the slowest routes and the gauges](img/server-metrics.png)

[The same page in the dark theme](img/server-metrics-dark.png)

## Logging

The logging page at `/server/logging` shows the level the CDR logs at per
module (`GET /management/loggers`), each marked configured or changed against
the filter the CDR started with. Apply replaces the filter
(`POST /management/loggers`) while you look into a problem, and Reset to
configured puts the boot filter back (`DELETE /management/loggers`). The log
lines themselves go to your log stack.

![The Logging page: the level of each module, two of them changed, and the filter](img/server-logging.png)

[The same page in the dark theme](img/server-logging-dark.png)

## Activity

The activity page at `/server/activity` shows what the CDR does now, from the
gauges it samples (`GET /management/metrics/{name}`): the requests in flight,
the database connections in use of each pool, the runtime's tasks, queue and
workers, and the resident memory. A gauge the CDR does not export shows its
refusal in its place. Sessions and running queries are not listed, because
the CDR keeps no record of them.

![The Activity page: the requests in flight, the database connections, the runtime tasks and the memory in use](img/server-activity.png)

[The same page in the dark theme](img/server-activity-dark.png)

## Settings

The Settings page at `/settings` lists the configuration the CDR runs with,
redacted, one card per section (`GET /management/env`), each setting under its
dotted key. That endpoint is off by default, and the page then names the
setting that opens it. Every value carries the From file badge: it comes from
`ferroehr.toml` or the CDR's environment, so the page shows it read-only, and
you change one in the file and restart the CDR.

![The Settings page: the redacted configuration, one card for each section, each value from the file](img/settings.png)

[The same page in the dark theme](img/settings-dark.png)

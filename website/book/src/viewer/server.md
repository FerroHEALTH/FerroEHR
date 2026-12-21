# Server

The Server pages, under **Console** in the sidebar, show the CDR as its
management surface reports it. That surface is the CDR's own extension at
`/management/` on the CDR's origin, and each endpoint answers only when the
deployment opts it in and the caller holds the ADMIN role. A page part whose
endpoint the CDR refuses shows the refusal with its status while the rest
still show.

## Overview

The overview at `/server` reads the full status (`GET /management/status`),
the readiness with each indicator's detail (`GET /management/health`) and the
build (`GET /management/info`) at once.

![The Server overview: the production safeguards, the CDR's readiness and profile, its components, and its build and licence](img/server.png)

[The same page in the dark theme](img/server-dark.png)

- **Production safeguards.** Every separation a production deployment is
  expected to have made. One the CDR reports as not made is **Open**, one the
  configuration accepts by name is **Accepted**, and the rest are **Closed**.
  The open ones come first.
- **Status.** The readiness, up, degraded or down, with the CDR's phase, the
  deployment profile and the ITS-REST release it serves.
- **Components.** Each dependency the readiness probe checks, with its state
  and detail. A CDR that is not ready answers `503` and still names them.
- **Build and licence.** The release, the commit, when and with which
  compiler it was built, the openEHR releases it serves, the licence in force
  and the support period of the release.

The viewer finds the management surface at `cdr.management_path`, the path
the CDR's own `management.base_path` sets.

## Health

The health page at `/server/health` shows whether the CDR answers its public
status, whether it is ready and in which phase, and each dependency its
readiness probe checks (`GET /management/health`) with its state and detail.
A degraded dependency still passes; a dependency that is down makes the CDR
not ready, and the CDR then answers `503` with the same document, which the
page still draws. **Check again** reads both once more.

![The health page: whether the CDR answers, its readiness and phase, and each check with its state and detail](img/server-health.png)

[The same page in the dark theme](img/server-health-dark.png)

## Repository

The repository page at `/server/repository` names the repository's system id,
the version id scheme it gives every version and the deployment profile, from
the redacted effective configuration (`GET /admin/config`), and counts what it
holds: EHRs and compositions with AQL counts, composition versions and
contributions with the admin reports (`GET /admin/report/{report}/count`),
and the templates and stored queries the CDR lists.

![The repository page: its identity and what it holds](img/server-repository.png)

[The same page in the dark theme](img/server-repository-dark.png)

## Identity feed

The identity feed at `/server/identity` lists the patient identity messages
from the master patient index that the CDR refused
(`GET /admin/pmir/messages`): when each arrived, its refusal code, how often
it was applied and the identifiers and subjects it keeps split, as counts.
The CDR answers no identifier value, so the page shows none. Retry applies a
message again; Settle closes it unapplied, keeping its splits or lifting
them, with your reason.

![The identity feed: the refused messages with Retry and Settle](img/server-identity.png)

[The same page in the dark theme](img/server-identity-dark.png)

## Integrity

The integrity page at `/server/integrity` runs the CDR's storage sweep
(`POST /admin/integrity/verify`) when you choose Verify now, over every stored
version or one EHR's. The sweep compares each version's stored body with the
rows the query engine reads, and the page shows the result, the counts, the
time it took and each version whose two copies disagree.

![The integrity page: a sweep with one mismatch](img/server-integrity.png)

[The same page in the dark theme](img/server-integrity-dark.png)

## API and SMART

The API and SMART page at `/server/api` lists the interfaces the CDR serves,
with the openEHR releases its build names (`GET /management/info`) and the
base paths the viewer reaches them at, and links the CDR's OpenAPI document.
Below them it shows the SMART discovery document
(`GET /.well-known/smart-configuration`, SMART App Launch 2.2.0): the issuer,
the grant types, the PKCE methods, the scopes and the capabilities.

![The API and SMART page](img/server-api.png)

[The same page in the dark theme](img/server-api-dark.png)

## Metrics

The metrics page at `/server/metrics` shows the values the CDR exports on its
management surface now (`GET /management/metrics` and
`/management/metrics/{name}`). The requests, the server errors and the
slowest routes come from the request duration histogram since the CDR
started, each route's p50 and p95 read from its buckets. Every gauge follows
with its labels and value. The page links the Prometheus endpoint
(`GET /management/prometheus`), where your metrics stack keeps the series
over time.

![The metrics page: traffic, the slowest routes and the gauges](img/server-metrics.png)

[The same page in the dark theme](img/server-metrics-dark.png)

## Logging

The logging page at `/server/logging` shows the level the CDR logs at per
module (`GET /management/loggers`), each marked configured or changed against
the filter the CDR started with. Apply replaces the filter
(`POST /management/loggers`) while you look into a problem, and Reset to
configured puts the boot filter back (`DELETE /management/loggers`). The log
lines themselves go to your log stack.

![The logging page: the levels per module and the filter](img/server-logging.png)

[The same page in the dark theme](img/server-logging-dark.png)

## Activity

The activity page at `/server/activity` shows what the CDR does now, from the
gauges it samples (`GET /management/metrics/{name}`): the requests in flight,
the database connections in use of each pool, the runtime's tasks, queue and
workers, and the resident memory. A gauge the CDR does not export shows its
refusal in its place. Sessions and running queries are not listed, because
the CDR keeps no record of them.

![The activity page: the figures and the database pools](img/server-activity.png)

[The same page in the dark theme](img/server-activity-dark.png)

## Settings

The Settings page at `/settings` lists the configuration the CDR runs with,
redacted, one card per section (`GET /admin/config`), each setting under its
dotted key. Every value carries the From file badge: it comes from
`ferroehr.toml` or the CDR's environment, so the page shows it read-only, and
you change one in the file and restart the CDR.

![The Settings page: the configuration by section](img/settings.png)

[The same page in the dark theme](img/settings-dark.png)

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
names each check and its state without the detail. A page part whose endpoint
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
- **Status.** The readiness, up, degraded or down, with the CDR's phase, the
  deployment profile and the ITS-REST release it serves.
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
holds: EHRs, compositions and parties with AQL counts, composition versions
and contributions with the admin reports (`GET /admin/report/{report}/count`),
and the templates and stored queries the CDR lists. The counts of EHRs and
compositions leave out every EHR whose `EHR_STATUS.is_queryable` is false; the
admin reports do not.

**Dump…** writes every EHR and every party to an archive on the CDR's own file system
(`POST /admin/dump`), as canonical JSON or XML, in loose files, a ZIP or a 7z
file. The archive holds patient data, so protect the location as you protect
the database. **Load…** reads such an archive back (`POST /admin/load`) and
leaves out an EHR or a party whose id the repository already holds. Both ask for a
confirmation and need the CDR's admin API and its admin role. The page then
names each one the CDR left out, with the CDR's reason, and each it loaded that
names a party nobody holds, or shows the status of a refusal.

The dialog counts the EHRs and parties the CDR has done, and the work takes as
long as it needs: `server.request_timeout` does not end it. Keep the page open
until it shows the outcome. When you leave the page the CDR goes on, and only
its log says how the work ended. The viewer gives up on a CDR that is silent
for longer than `cdr.timeout`, and then says that it does not know the outcome.
You can then ask for the same dump or load again: the CDR refuses it while the
first one runs, and a load leaves out what the repository already holds.
A dump that did not finish leaves no archive that **Load…** would open. A load
that stopped keeps the EHRs it had finished; run it again for the rest.

![The Repository page: the system id and version id scheme, what the repository holds in numbers, and Dump and Load](img/server-repository.png)

[The same page in the dark theme](img/server-repository-dark.png)

## Identity feed

The identity feed at `/server/identity` lists the patient identity messages
from the master patient index that the CDR refused
(`GET /admin/pmir/messages`): when each arrived, its refusal code, how often
it was applied and the identifiers and subjects it keeps split, as counts.
The CDR answers no identifier value, so the page shows none. Retry applies a
message again; Settle closes it unapplied, keeping its splits or lifting
them, with your reason.

![The Identity feed page: two refused messages with their reason, the attempts and what they keep split, each with Retry and Settle](img/server-identity.png)

[The same page in the dark theme](img/server-identity-dark.png)

## Integrity

The integrity page at `/server/integrity` runs the CDR's storage sweep
(`POST /admin/integrity/verify`) when you choose Verify now, over every stored
version or one EHR's. The sweep compares each version's stored body with the
rows the query engine reads, and the page shows how far it is, each version
whose two copies disagree as it is found, and at the end the result, the counts
and the time it took. The check takes as long as it needs; no request limit ends
it. When you leave the page the check stops. A check that stops before its end
is shown as **Stopped**: it says nothing of the versions it did not reach, so run
it again. A sweep that read no version, as for an EHR id the CDR does not hold,
says that there was nothing to check.

![The Integrity page after a sweep that found one version whose two copies disagree](img/server-integrity.png)

[The same page in the dark theme](img/server-integrity-dark.png)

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

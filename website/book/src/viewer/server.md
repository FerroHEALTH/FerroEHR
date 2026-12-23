# Server

The Server pages, under **Console** in the sidebar, show the CDR as its
management surface reports it. That surface is the CDR's own extension, and
each endpoint answers only when the deployment opts it in and the caller holds
the ADMIN role. A page part whose endpoint the CDR refuses shows the refusal
with its status while the rest still show.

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

## Health

The health page at `/server/health` shows whether the CDR answers its public
status, whether it is ready and in which phase, and each dependency its
readiness probe checks (`GET /management/health`) with its state and detail.
A degraded dependency still passes; a dependency that is down makes the CDR
not ready, and the CDR then answers `503` with the same document, which the
page still draws. **Check again** reads both once more.

## Repository

The repository page at `/server/repository` names the repository's system id,
the version id scheme it gives every version and the deployment profile, from
the redacted effective configuration (`GET /admin/config`), and counts what it
holds: EHRs, compositions and parties with AQL counts, composition versions
and contributions with the admin reports (`GET /admin/report/{report}/count`),
and the templates and stored queries the CDR lists. The counts of EHRs and
compositions leave out every EHR whose `EHR_STATUS.is_queryable` is false; the
admin reports do not.

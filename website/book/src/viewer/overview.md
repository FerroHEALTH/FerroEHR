# Overview

The overview, at `/`, is the page the viewer opens on. Its EHRs and
compositions count the records you may read that are queryable, and it shows
no patient; **Find a patient** opens the
[patient list](patients.md). Each part is its own read of the CDR with your
credential, made at the same time as the others, so a part the CDR refuses
or cannot answer is drawn as its failure while the rest still show.

![The overview: the EHRs, compositions, templates and stored queries the CDR holds, Needs attention, the compositions committed per day, the CDR's status and the stored queries by namespace](img/overview.png)

[The same page in the dark theme](img/overview-dark.png)

- **Four counts.** The EHRs, with those created in the last seven days; the
  compositions, with those committed today; the operational templates, ADL
  1.4 and ADL 2; and the stored queries, with the namespaces they fall
  under. The counts are AQL `COUNT` queries and the template and stored
  query lists of ITS-REST.
- **Needs attention.** One row for each part that could not be read, and
  one when the CDR's status is not `UP`. Each row links to Help. With
  nothing to report, one quiet line says so.
- **Compositions committed per day.** The composition versions committed on
  each of the last 14 days, each day bounded by its midnights in the site's
  time zone (`site.time_zone`).
- **Stored queries by namespace.** Each namespace with its number of
  distinct stored queries, the largest first. A qualified name is
  `{namespace}::{query-name}` (ITS-REST 1.1.0, Qualified query name), and a
  query is counted once whatever its versions.
- **The CDR.** Its status, its release and the ITS-REST release it
  implements, from its public status document.

The CDR logs each read in its access log as it logs any client's.

![The overview of a CDR that refused every read: each count shows Not read, and Needs attention lists one row for each read with its failure](img/attention.png)

[The same page in the dark theme](img/attention-dark.png)

![The overview of an empty CDR: no EHR, no composition and no stored query](img/empty.png)

[The same page in the dark theme](img/empty-dark.png)

# Contributions

The **Contributions** tab at `/patients/{ehr_id}/contributions` lists the
record's contributions of the last 30 days, newest first: each one's commit
time, committer, change type and the versions it commits, named by the
composition they hold or as the EHR status, the access settings or the
directory, with their count. A chart above the list counts them per day.
Filter the list by text, and narrow it by **Change type** and
**Committer**; the filtering runs in your browser, so no name reaches an address. The list is the CDR's own
extension (`GET /ehr/{ehr_id}/contribution` below the extensions path), each
contribution's versions are ITS-REST 1.1.0's
`GET /ehr/{ehr_id}/contribution/{uid}`, and the composition names are one AQL
query over the record's versions of the window. A window with more than 200
contributions lists the newest 200 and says so.

![A record's contributions of the last 30 days](../img/record-contributions.png)

[The same page in the dark theme](../img/record-contributions-dark.png)

![A record's contributions narrowed to one change type](../img/record-contributions-narrowed.png)

[The same page in the dark theme](../img/record-contributions-narrowed-dark.png)

## Commit several changes

**Commit several changes** opens `/patients/{ehr_id}/contributions/new`, where
you stage changes and commit them as one contribution, which the CDR takes
whole or not at all. **Stage a change** offers a new composition, in the form
its template builds, a new version of one of the record's 50 newest
compositions, in its form filled from the version it replaces, and a change of
the EHR status. Your browser holds the staged changes until you commit; the
viewer's server keeps none, so leaving the page drops them. Select a staged
change to see what it writes, **Edit** it, or remove it.

Give a description and the change type for the audit, and commit. The
description is written to the contribution's audit and to each version's. When
someone saved a newer version of one of them since you staged it, the CDR
refuses the contribution with a `412`. This and every other refusal commits
nothing and keeps every staged change.

The write is ITS-REST 1.1.0's `POST /ehr/{ehr_id}/contribution`. Each new
version names the version it replaces. The committer the viewer states is your
login at the provider, or your user name when you sign in with a CDR account;
the CDR checks it against the caller.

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

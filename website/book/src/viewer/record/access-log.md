# Access log

The **Access log** tab at `/patients/{ehr_id}/access-log` lists who accessed
the record in the last 30 days, newest first, as the CDR recorded it: when,
the accessor with their kind, roles and organisation, the action, what the
access reached and its outcome, marked **Justified** or **Emergency** when it
stood on an access justification or emergency access. Narrow the list by
**Action**, **Outcome**, **Accessor** and **Ground** in your browser, so no
name reaches an address. The person's own reads of their log are left out
until you switch on **Include the person's own reads**. An entry whose
retention ended shows as removed, with the date. **Open** shows one entry:
what happened, with the purpose, the ground, the operation, the client and
the request id, and the items it reached with their template and version.
The page never shows a justification's reason, a query's text or the
credential's subject.

The log is the draft access log package's resource
(`GET /ehr/{ehr_id}/access_log` and `.../access_log/{uid}` below the openEHR
path, `docs/specifications/access-log`). The CDR serves it to the person,
their representative and a reviewer, and records each read of it in the log
itself, so opening this page is logged. A window with more than 1000
entries lists the newest 1000 and says so.

![The Access log tab: the accesses of the last 30 days with their accessor, action, what they reached and their outcome, one justified and one emergency access marked](../img/record-access-log.png)

[The same page in the dark theme](../img/record-access-log-dark.png)

![One entry of the access log: what happened, with the accessor, role, organisation, ground, purpose, action, client and request id, and the item it reached](../img/record-access-log-entry.png)

[The same page in the dark theme](../img/record-access-log-entry-dark.png)

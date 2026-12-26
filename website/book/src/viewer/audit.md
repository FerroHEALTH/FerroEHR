# Audit trail

**Audit trail**, under Console at `/audit`, lists the CDR's audit records of
a range of days, today by default. The viewer reads them through the IHE
RESTful ATNA retrieval, ITI-81 (`GET /ferroehr/rest/fhir/r4/AuditEvent`),
with your credential. Without the CDR's admin role you meet the no-access
page; a CDR whose local Audit Record Repository (`[audit.store]`) is off
answers a refusal the page shows with its status.

![The audit trail: each record's time, principal, operation, action, patient and outcome](img/audit.png)

[The same page in the dark theme](img/audit-dark.png)

- **Each record** shows its time, the principal that asked, the ITS-REST
  operation, the action (create, read, update, delete or execute), the
  patient and the outcome.
- **The patient** is shown by name, sex, date of birth and the last
  characters of the subject id. A record names its patient by the subject's
  identifier and the namespace that issued it; the viewer reads the patient
  with both in the body of an AQL query, so the identifier never reaches your
  browser. Two namespaces may issue the same identifier, so a subject no listed
  record has in that namespace, or a record that names no namespace, shows no
  name and links no record: the cell says which, over the last characters of
  the identifier. A patient whose record is archived, restricted or not queryable
  is shown so too, since AQL leaves that record out.
- **Principal, Days, Outcome and Action** narrow the trail: the records of
  one principal, matched whole (the search's `agent`), a range of days, the
  records that did not succeed, and one action. They travel in the page's
  address; no patient ever does. The CDR pages the trail, 25, 50 or 100
  records at a time.

- **Patient** narrows the trail to the records about one patient. Search
  by name, date of birth, identifier or EHR id and choose. The viewer reads
  the identifier the record names its patient by and the namespace that issued
  it, and asks the CDR with both in the search's body
  (`POST /ferroehr/rest/fhir/r4/AuditEvent/_search`), so it stands in no address and never reaches your browser. A reload of the page shows every
  patient again. A record that names its patient by no identifier has no trail
  of its own. Neither has a patient whose identifier another patient has too,
  when neither namespace is a URI: FHIR's search names no such namespace, and
  the page says so.

Reading the trail is itself logged: the CDR records the search, and
each patient a page names.

![The audit trail narrowed to the records that did not succeed](img/audit-failures.png)

[The same page in the dark theme](img/audit-failures-dark.png)

![The audit trail narrowed to the records of one principal](img/audit-principal.png)

[The same page in the dark theme](img/audit-principal-dark.png)

**Export** downloads the records the filters select as the FHIR R4
searchset Bundle the CDR's ITI-81 search answers (`application/fhir+json`),
up to 1000 records, the format any ATNA tool reads. The viewer passes the
Bundle through unchanged, so the CDR's masking and access rules hold, and
adds no patient name or birth date. The file is named by its days only,
and the viewer sends it with `Cache-Control: no-store`, so no cache keeps it. The button shows when the CDR lets you
read the trail.

## One record

The time of a record on the trail opens it at `/audit/{id}`, where `{id}` is
the id the CDR gave the record. The viewer reads it as the FHIR R4 read of the
record (`GET /ferroehr/rest/fhir/r4/AuditEvent/{id}`), with your credential,
and the CDR logs that read too.

- **Event** holds the type, action, time, source, outcome, operation and
  request id the record gives.
- **Participants** lists each agent with its role, its network address and
  whether it asked for the access.
- **Objects** lists the patient, by name, sex, date of birth and the last
  characters of the subject id, and every other object the record names. The
  patient links to the record, and a composition to its version.
- **Stored document** is the `AuditEvent` as JSON, with a button that copies
  it. The viewer masks the patient's identifier and the text of every query as
  `****` before the document reaches your browser.

## Delivery

**Delivery**, at `/audit/delivery`, shows how the CDR delivers its audit
records to the Audit Record Repositories its configuration names, over IHE
ITI-20 (`GET /ferroehr/rest/extensions/v1/admin/audit-delivery`). It needs the
CDR's admin role.

- **Each sink**, the FHIR feed or syslog, shows how many records it delivered
  today, how many wait and since when, and how many the CDR parked. Below them
  stand its host and port, the format, and when its client certificate
  expires. "Today" starts at midnight UTC.
- **A sink that cannot deliver** says why and when it last tried. The CDR tries
  it again by itself.
- **Parked records** are those the CDR stopped offering, each with its log, its
  id, the reason and the time, and nothing it holds. The page lists the oldest
  1000.
- **Retry all now** offers every parked record again (`POST .../retry`). A
  record whose retention ended first has nothing left to deliver and stays
  parked.

![The Delivery page: a syslog sink that does not take records, with what it delivered, what waits and the two parked records](img/audit-delivery.png)

[The same page in the dark theme](img/audit-delivery-dark.png)

# Access log

**Access log**, under Console at `/access-log`, lists the accesses to every
record across the CDR for the privacy officer, the last seven days by
default. Two kinds of query stand in the log
[without whose data they read](../audit.md#what-a-querys-record-does-not-name). The viewer reads it with your credential (`GET
/ferroehr/rest/extensions/v1/admin/access-log`). Without the CDR's admin
role you meet the no-access page; a CDR whose audit store is off answers a
refusal the page shows with its status.

The accesses to one record are on its own tab:
[Access log](patients.md#access-log) under **Patients**.

- **The cards** count the accesses your filters select, those an emergency
  admitted and those the CDR refused.
- **Each access** shows its time, who accessed with their roles and
  organisation, the patient, the ground the decision relied on, the action
  and the outcome. **Open** draws the entry as the patient's own access log
  does. An entry whose retention ended is shown as removed.
- **The patient** is shown by name, sex, date of birth and the last
  characters of the subject id, which the viewer reads from the patient
  list. A record the patient list does not hold is shown as such.
- **Days, Outcome and Ground** narrow the log: a range of days, the refused
  accesses, and those a justification or an emergency admitted. They travel
  in the page's address; no patient and no accessor ever does.

![The access log after a check of its chain: how many accesses, emergencies and refusals, and each access with its accessor, patient, ground and outcome](img/access-log-review.png)

[The same page in the dark theme](img/access-log-review-dark.png)

**Verify the chain** asks the CDR to recompute the log's chain and check it
against its newest signed checkpoint (`POST
/ferroehr/rest/extensions/v1/admin/access-log/verify`). The page says
whether the log is intact, does not verify, or has no checkpoint to verify
against.

**Newest checkpoint** names the CDR's newest signed checkpoint of the log, when
it was signed and the last record it covers. **Sign a checkpoint** asks the CDR
to sign the log as it stands (`POST
/ferroehr/rest/extensions/v1/admin/access-log/checkpoint`). A CDR without a
signing key refuses with `409`.

**Erase** replaces one entry by a tombstone, for an erasure a law orders before
the entry's retention ends (`POST
/ferroehr/rest/extensions/v1/admin/access-log/erase`). It cannot be undone.
The confirmation asks for the law, the provision and the ground in words, which
the CDR records in the tombstone. The log then shows the entry as removed.

The CDR logs every search here, each patient a page names, and every entry
you open.

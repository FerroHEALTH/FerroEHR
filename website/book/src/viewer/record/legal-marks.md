# Legal marks

The **Legal marks** tab at `/patients/{ehr_id}/legal-marks` shows the four
marks the law asks the CDR to keep beside the record's content, each read
from FerroEHR's own admin extensions and each write behind a confirmation.
The tab needs the CDR's admin API (`api.admin`) and, with `[authz.rbac]` on,
the admin role; a register the CDR refuses shows its status in place of its
content.

![A record's Legal marks: the restriction register, the objection to research processing, the compositions held from the person and the retention facts](../img/record-legal-marks.png)

[The same page in the dark theme](../img/record-legal-marks-dark.png)

- **Restriction of processing** (GDPR Art. 18) lists every request, newest
  first, with its ground, what it covers (the whole EHR or one composition),
  when it was placed and when it was lifted. A lift keeps the request in the
  register. **Place a restriction** asks for what it covers, the ground (one
  of the four points of Art. 18(1) or a member-state rule) and an optional
  note (`POST /admin/restriction`); **Lift** in an open request's row menu
  ends it (`POST /admin/restriction/lift`).
- **Objection to research processing** (GDPR Art. 21(6)) says whether an
  objection stands, when the person objected and any public-interest
  override. **Record an objection** records it
  (`POST /admin/research-objection`), and the record leaves population
  queries, Extracts and the event stream; reads for care are unaffected.
- **Access delay** (EHDS Art. 3(3)) lists the compositions held from the
  person's own access, with the basis, the end and **Release…**
  (`POST /admin/access-delay/release`). **Hold a composition** asks for the
  composition, the basis the register shows and optionally the last day of
  the hold; the hold ends when that day ends in the site's time zone, and
  without one the CDR's limit (`access_delay.hours`) decides
  (`POST /admin/access-delay`, which needs `[privacy.access_delay]` on).
- **Retention** shows the jurisdiction and anchor the retention period runs
  from, any EHR-wide hold and how many objects are held from disposal
  (`GET /admin/retention/anchor` and `GET /admin/retention/hold`).

![Place a restriction: what it covers, the ground and a note](../img/record-legal-marks-restrict.png)

[The same dialog in the dark theme](../img/record-legal-marks-restrict-dark.png)

![Hold a composition from the person: the composition, the basis and the last day](../img/record-legal-marks-hold.png)

[The same dialog in the dark theme](../img/record-legal-marks-hold-dark.png)

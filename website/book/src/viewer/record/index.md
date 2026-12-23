# A record

A patient's name in the list, or **Open record** in its row's menu, opens
the record at `/patients/{ehr_id}`. Its header repeats the patient's name
beside its initials, sex, date of birth with the age, masked subject id with
**Reveal**, and the EHR id, with the *Queryable* and *Modifiable* badges of
its current `EHR_STATUS` and the line that your view is logged. The header
is the EHR's row of the patient list, read with the EHR id alone. Its tabs
open the record's views, each with its own chapter here except the
**Summary**, which this one describes. On a phone the tabs stay in one row
that scrolls sideways; from a tablet up they wrap. Dates are written day
first in English ("16 Dec 2026") and in Dutch.

Before a page of a record is drawn, the viewer asks the CDR for its status
(`GET /ehr/{ehr_id}/ehr_status`). When the CDR refuses, because you may not
read the record or because its processing is restricted (GDPR Art. 18), the
page says so with the refusal's code and shows no part of the record: a
refused record is never drawn as an empty one. **Status**, **Care**,
**Access**, **Legal marks** and **Access log** show no recorded content and
draw a refusal of their own.

Each list is read by AQL that names the EHR in the `openehr-ehr-id` header
(ITS-REST 1.1.0 Query API), so a record that is not queryable shows its
content too. The CDR leaves out of a query what you may not read and does not
say so, because the fact that a person restricted access must not be visible
to you (Regulation (EU) 2025/327 Art. 8). An empty list therefore reads "The
CDR returned no …" and every record carries the line that something may be
left out. A list shows at most its newest 200 entries (500 laboratory
results) and says when the record holds more.

## Open a refused record on a reason

When no care relationship of yours covers a record, the page asks for a
purpose of use, from the list the CDR accepts
(`GET /ferroehr/rest/extensions/v1/access/purposes`), and for your reason in
1 to 1000 characters. **Open for 15 minutes** sends both with every request
for that record, in the headers the CDR names, and with no other request.
The access policy decides whether they open the record and whether the
purpose is an emergency ([Justified access outside the care
relationships](../../access-control.md#justified-access-outside-the-care-relationships)).
When it does not admit them, the page says so and asks again.

A line on the record says until when the access holds, and **End now** closes
the record. The patient reads your reason in their access log. It may hold
health data, so the viewer keeps it in your session on the server and never
in your browser, an address or a log.

A purpose for everything you do is a choice under **Preferences**. Without
one the viewer declares the purpose the site configures
(`cdr.purpose_of_use`). An access policy that requires a purpose
(`purpose_required`) refuses every record to a user with neither, and the
page then says so; a site with such a policy sets `cdr.purpose_of_use`.

## Summary

**Vital signs** leads with the latest reading of each vital sign the
record holds, each read by AQL ordered by its event time with `LIMIT 1`:
blood pressure (`openEHR-EHR-OBSERVATION.blood_pressure.v2`, `at0004` over
`at0005`), pulse (`pulse.v2`, `at0004`), temperature (`body_temperature.v2`,
`at0004`), respiration (`respiration.v2`, `at0004`), SpO₂
(`pulse_oximetry.v1`, `at0006`) and consciousness (`acvpu.v1`, `at0004`),
with the time of the latest reading and the NEWS2 total score
(`news2.v1`, `at0028`) when the record holds one. A value is flagged
*High* or *Low* by the normal status it carries (RM 1.2.0
`DV_ORDERED.normal_status`); the viewer computes no flag of its own.
A unit is written by the print symbol UCUM gives it (`mm[Hg]` as
"mm Hg", `Cel` as "°C"), as the CDR's terminology answers it from the
terminology server; a unit it answers no symbol for, or a CDR whose terminology extension or
terminology server is off, keeps the UCUM code the CDR stores. **Trends** opens the
Results tab.

The **Summary** shows the record's four latest compositions with their
composer and start time, beside three lists read by AQL with the EHR id as
the query's one parameter (ITS-REST 1.1.0, `POST /query/aql`):

- **Problems:** `openEHR-EHR-EVALUATION.problem_diagnosis.v1`, the name
  (`at0002`) and the onset (`at0077`).
- **Medication:** `openEHR-EHR-INSTRUCTION.medication_order.v3`, the
  medication item (`at0070`), the directions (`at0009`) and the route
  (`at0091`).
- **Allergies and intolerances:**
  `openEHR-EHR-EVALUATION.adverse_reaction_risk.v1`, the substance
  (`at0002`) and the manifestation of a reaction (`at0011`).

A problem's onset reads "Since" with its day, month or year. A list the CDR
refuses shows its status beside the others. **All** beside the recent
compositions opens the record's composition list.

![A record's summary: the latest vital signs with their NEWS2 score, the recent compositions, the problems, the medication and the allergies of an invented patient](../img/record-summary.png)

[The same page in the dark theme](../img/record-summary-dark.png)

## Delete an EHR

**Delete EHR…** in the header's More menu asks you to type the first eight
characters of the EHR id, then deletes the EHR and everything it holds for
good (ITS-REST 1.1.0 Admin API, `DELETE /admin/ehr/{ehr_id}`). It needs the
CDR's admin API (`api.admin`) and, with `[authz.rbac]` on, the admin role; a
refusal shows the CDR's status on the record. **Copy EHR id** puts the whole
id on the clipboard.

![The dialog that deletes an EHR once you type the first eight characters of its id](../img/delete-ehr.png)

[The same page in the dark theme](../img/delete-ehr-dark.png)

# Retention

**Retention**, under Console at `/retention`, shows how long the CDR keeps
each kind of record and which EHRs are due for disposal. The viewer reads
the CDR's retention register (`GET /ferroehr/rest/extensions/v1/admin/retention/policy`)
and its due list (`.../admin/retention/due`) with your credential. Without
the CDR's admin role you meet the no-access page.

![The retention page: the register's rules and the EHRs due for disposal](img/retention.png)

[The same page in the dark theme](img/retention-dark.png)

- **Rules** lists every period of the register: its jurisdiction, what it
  applies to, how long it keeps a record, what it counts from (the last
  commit, the subject's death or coming of age) and the legal ground it
  rests on. This is the register GDPR Art. 30(1)(f) and EHDS Annex II 3.4
  are answered from.
- **Due for disposal** lists the EHRs whose period has run and that carry no
<<<<<<< ours
  EHR-wide hold, oldest first, with how many objects are due and how many a
  per-object hold keeps. Each patient is shown by name, sex, date of birth
  and the last characters of the subject id, read by
=======
  EHR-wide hold, oldest first, with the content the period covers (its kind, and
  the priority category and origin it is keyed on), how many objects are due and
  how many a per-object hold keeps. Each patient is shown by name, sex, date of birth
  and the last characters of the subject id, read from the patient list by
>>>>>>> theirs
  the EHR id; the name opens the record. The page reads the first 100 and
  says when more are due.

The CDR disposes of nothing on a timer. Disposing of a due record is the
controller's decision, carried out as a physical delete, and the audit trail
keeps that it happened.

## Add a rule

**Add a rule** opens a sheet that declares a period in the register: the
jurisdiction, the kind of record it applies to, an optional EHDS priority
category, how many years it keeps a record, what it counts from and the
legal citation it rests on. The viewer sends it to the CDR
(`PUT /ferroehr/rest/extensions/v1/admin/retention/policy`), which replaces
an earlier rule for the same kind, category and jurisdiction. A rule the
CDR refuses comes back with its status, and the sheet keeps what you typed.

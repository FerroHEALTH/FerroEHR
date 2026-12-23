# Patients

The patient list, at `/patients`, shows every EHR the CDR holds, newest
first, with its subject's name, date of birth and sex. **Find a patient** on
the overview opens it, as does **Patients** under Records in the sidebar.

Each row shows:

- **Patient, Born and Sex:** read from the subject's `PERSON` in the CDR's
  demographic store at the paths of `[authz.party_binding.patient]`. An EHR
  whose subject has no `PERSON` there, such as one under a pseudonym from an
  identity source, says *No demographics*.
- **Subject:** the namespace and the subject id with all but its last four
  characters masked. **Reveal** reads the whole id from the EHR's
  `EHR_STATUS` (ITS-REST 1.1.0, `GET /ehr/{ehr_id}/ehr_status`) and masks it
  again after 15 seconds.
- **EHR id:** its first eight characters; the whole id is in the tooltip.
- **Compositions and Last commit:** the compositions the EHR holds and when
  one was last committed.
- **Status:** *Queryable*, or *Not queryable* or *Not modifiable* as the
  current `EHR_STATUS` says.

The search box takes a part of a name, a date of birth (`1980-01-31` or
`31-01-1980`), a whole subject id or an EHR id, alone or together. The
search travels in a `POST` body, so no name, date of birth or identifier is
in an address, a browser history or a proxy log. A search that matches more
than 1,000 patients asks for more of the name or the date of birth.

Three filters above the list narrow it: **Status** to *Needs attention*
(an EHR that is not queryable or not modifiable), **Last commit** to the
*Last 2 days* and **Compositions** to *Over 100*. They travel in the same
`POST` body as a search and combine with it. **View** hides or shows the
columns past the name, all shown at first.

The list is the CDR's `POST {extensions}/admin/patient-list`, read with your
own credential, so it needs the CDR's admin API (`api.admin`) and, with
`[authz.rbac]` on, the admin role. The CDR writes every page, search and
reveal to its access log, with each EHR listed and each `PERSON` shown; see
[the patient list](../operations-admin-apis.md#the-patient-list).

![The patient list: each EHR with its patient, date of birth, sex, masked subject, EHR id, compositions, last commit and status](img/patients.png)

[The same page in the dark theme](img/patients-dark.png)

![The patient list narrowed by a search for a name](img/patients-search.png)

[The same page in the dark theme](img/patients-search-dark.png)

![The patient list filtered to the records that need attention, each not queryable or not modifiable](img/patients-attention.png)

[The same page in the dark theme](img/patients-attention-dark.png)

![A row's subject id revealed in full, to be masked again after 15 seconds](img/patients-reveal.png)

[The same page in the dark theme](img/patients-reveal-dark.png)

## A new EHR

**New EHR** above the list opens a form for the subject's namespace and id,
an optional EHR id and the two status switches, **Queryable** and
**Modifiable**. **Create EHR** sends an `EHR_STATUS` with the subject as a
`PARTY_SELF` whose `PARTY_REF` to a `PERSON` holds the id as a `GENERIC_ID`
of the namespace's scheme: `POST /ehr`, or `PUT /ehr/{ehr_id}` with a given
id (ITS-REST 1.1.0 EHR API). Leave both subject fields empty for an EHR with
no subject; give one without the other and the form asks for both. A subject
or an EHR id the CDR already holds comes back as its `409`, and any other
refusal with the CDR's status. The new record opens once the CDR made it.

![The new EHR form, with the subject namespace and subject id, and the confirmation that the CDR created the EHR](img/new-ehr.png)

[The same page in the dark theme](img/new-ehr-dark.png)

![The new EHR form refusing a subject id given without its namespace](img/new-ehr-refused.png)

[The same page in the dark theme](img/new-ehr-refused-dark.png)

## Import an EHR Extract

**Import EHR Extract** takes one file holding a whole EHR as a canonical
`EXTRACT`, in JSON or XML. A file that opens with neither JSON nor XML is
refused before the CDR is asked.

**Check** sends the file to the CDR's `POST {extensions}/message/import-check`,
which writes nothing, and draws what it found: whether the file parses as an
EHR Extract, whether the CDR already holds the EHR or its subject, whether
every template the compositions name is uploaded, and whether every
composition passes its template. A failed check names the missing templates
and counts the compositions that fail, never their content. The CDR stores
imported compositions as they are, so the import waits until every check
passes: upload a missing template, then check again. A different file needs
its own check.

**Import** sends the checked file to `POST {extensions}/message/import`,
which makes a new EHR from it, and opens the new record.

![The Import EHR Extract page with a file chosen](img/import-extract.png)

[The same page in the dark theme](img/import-extract-dark.png)

![The check before an import: what passed, and the compositions it would import](img/import-check.png)

[The same page in the dark theme](img/import-check-dark.png)

![A check before an import that failed: 2 of 4 checks passed, a template is missing, and the import button is disabled](img/import-check-failed.png)

[The same page in the dark theme](img/import-check-failed-dark.png)

## Open a record

A patient's name in the list, or **Open record** in its row's menu, opens
[the record](record/index.md).

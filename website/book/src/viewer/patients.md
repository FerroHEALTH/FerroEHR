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

The list is the CDR's `POST {extensions}/admin/patient-list`, read with your
own credential, so it needs the CDR's admin API (`api.admin`) and, with
`[authz.rbac]` on, the admin role. The CDR writes every page, search and
reveal to its access log, with each EHR listed and each `PERSON` shown; see
[the patient list](../operations-admin-apis.md#the-patient-list).

# Status

The **Status** tab at `/patients/{ehr_id}/status` shows the record's current
`EHR_STATUS`: whether it is queryable and modifiable, the subject masked with
**Reveal**, the EHR id, when and in which system the EHR was created, and
its other details. Below it, **Versions** lists every version of the status,
newest first, with its commit time, committer and the reason given for the
change (ITS-REST 1.1.0, `GET /ehr/{ehr_id}/ehr_status`,
`.../versioned_ehr_status/revision_history` and `GET /ehr/{ehr_id}`).

![A record's Status tab: the current EHR status with its facts, and its versions with commit time, committer and change](../img/record-status.png)

[The same page in the dark theme](../img/record-status-dark.png)

**Edit status** opens a sheet with the two switches, the subject namespace,
a new subject id and the reason for the change. The page never receives the
stored subject id: leave the field empty to keep it. **Save** commits the
next version with `If-Match` naming the version the sheet showed and the
reason as the version's audit description, change type modification
(`PUT /ehr/{ehr_id}/ehr_status` with `openehr-audit-details`). The reason
travels in that header, so it takes letters without accents, digits and
punctuation, and no double quote. When someone saved a newer version since
the sheet opened, the sheet keeps your input and says so; any other refusal
shows the CDR's status.

![The form that changes a record's status](../img/record-status-edit.png)

[The same page in the dark theme](../img/record-status-edit-dark.png)

![The confirmation that the record's status is saved](../img/record-status-saved.png)

[The same page in the dark theme](../img/record-status-saved-dark.png)

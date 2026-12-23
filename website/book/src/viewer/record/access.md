# Access

The **Access** tab at `/patients/{ehr_id}/access` shows the person's access
settings, the record's `EHR_ACCESS`: each directive with its kind (a
consent, restriction, opt-out or delegation), whether it permits or denies,
the data it covers, whom it names, its period and whether an emergency
overrides it, and the rule that holds where no directive applies. Below it,
**Versions** lists every version of the settings. The CDR shows the settings
only to the parties that may commit them, and settings of another scheme are
named and not drawn (`GET /ehr/{ehr_id}/ehr_access` and
`.../versioned_ehr_access/revision_history` below the extensions path).

![The Access tab: three directives with their kind, effect, coverage, names, period and emergency override, and the versions of the settings](../img/record-access.png)

[The same page in the dark theme](../img/record-access-dark.png)

**Edit settings** opens the form that commits the next version on the
person's instruction. Rename a directive, switch its emergency override,
remove it, or **Add a directive**: a new directive covers the whole record
and binds everyone, with its kind, its effect and an optional period from
one day to another in the site's time zone. A restriction and an opt-out
always deny. Every other part of a kept directive stays as stored. The
**Note** is the version's audit description. **Commit version N** sends the
settings with `If-Match` naming the version the form showed, change type
modification (`PUT /ehr/{ehr_id}/ehr_access` below the extensions path, the
CDR's own extension; no ITS-REST endpoint governs it). When someone
committed newer settings since the form opened, the form keeps your input
and says so; any other refusal shows the CDR's status.

![The access settings form: the directives with their names, one removed and one added, and the note](../img/record-access-edit.png)

[The same page in the dark theme](../img/record-access-edit-dark.png)

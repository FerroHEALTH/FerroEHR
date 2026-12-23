# Care

The **Care** tab at `/patients/{ehr_id}/care` lists the care relationships of
the record's subject: each carer with the care role, the period, the path the
carer holds it by (direct or through the team) and its state. The list opens
on the relationships live today. Choose another day under **Live on**, or turn
on **Ended ones too** for every relationship. A record whose status names no
subject has none. The list is FerroEHR's extension
`GET {extensions}/care_relationship`, and each carer's name comes from the
Demographic API. The subject id stays on the server.

![The Care tab: two live care relationships with their carer, care role, period, path and state](../img/record-care.png)

[The same page in the dark theme](../img/record-care-dark.png)

![The Care tab with the ended relationships shown too](../img/record-care-ended.png)

[The same page in the dark theme](../img/record-care-ended-dark.png)

**Add a care relationship** opens a sheet. Search the carer, a person, a group
or an organisation, by a part of its name or its whole identifier; the
record's own subject is left out. Choose the care role, search the
organisation in whose care the relationship is, and set the first day. A
relationship without a last day stays open. The CDR names the record's subject
as the source itself (`POST {extensions}/care_relationship`).

![The sheet that adds a care relationship: the carer, the care role, the provider and the period](../img/record-care-add.png)

[The same page in the dark theme](../img/record-care-add-dark.png)

The care roles are the members of the value set the access policy binds for
`care_role`, else HL7's `v3-ParticipationType`. The CDR reads them from your
terminology server, so the list needs `FERROEHR__API__TERMINOLOGY=true` and a
configured server. Without them the sheet offers *Participation* (`PART`)
only. The CDR checks every role against the bound value set when it commits,
and a refusal shows its status with what you entered kept.

A carer's name opens the relationship at `/patients/{ehr_id}/care/{uid}`: the
carer, the care role, the provider, the period, the path and the state, with
every version and who committed it. From there you change, end or remove it.
Each write names the version the page was drawn from, so a relationship someone
else changed meanwhile is refused and nothing is overwritten.

- **Change** saves a new role or period as the next version. A part you leave as
  it is goes back to the CDR as it was, with what the form does not show, such as
  the mappings of a role. The last day belongs to the period. An empty one
  leaves the end to the access policy, which gives a default end, keeps the
  period open or asks for a last day; the form then says so at the date.
- **End** closes the period today and leaves today out of it, so the carer loses
  the access from that moment on. Time the access policy allows after an end (its
  grace) still runs. The CDR judges the day in UTC. One that began today ends
  today too, with no day left in its period. A relationship that has not begun
  cannot be ended. If the CDR refuses an end, the page says that the carer still
  has access and points to **Remove**.
- **Remove** takes away one written by mistake
  (`DELETE {extensions}/care_relationship/{uid}`). The CDR keeps its earlier
  versions.

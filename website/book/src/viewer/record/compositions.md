# Compositions

The **Compositions** tab at `/patients/{ehr_id}/compositions` lists every
composition of the record, newest first, with its name, template, composer,
start time and version, 25, 50 or 100 to a page. Narrow it by a part of the
name and by the **Template** and **Composer** filters, which offer the values
the record's compositions hold. A narrowing travels in a `POST` body, so no
name reaches an address. Each page is three AQL queries with the EHR id and
every filter value as parameters (ITS-REST 1.1.0, `POST /query/aql`): the
page, the count of the narrowed list, and the values of each filter. **Copy
version id** in a row's menu puts the composition's version id on the
clipboard.

![A record's compositions, newest first, with their template, composer and time](../img/record-compositions.png)

[The same page in the dark theme](../img/record-compositions-dark.png)

![A record's compositions narrowed by template](../img/record-compositions-narrowed.png)

[The same page in the dark theme](../img/record-compositions-narrowed-dark.png)

## A new composition

**New composition** above the list opens a form at
`/patients/{ehr_id}/compositions/new`. Pick one of the CDR's ADL 1.4
templates and the viewer builds the form from its operational template
(ITS-REST 1.1.0, `GET /definition/template/adl1.4/{template_id}`): one card
per item of the composition, with the item's archetype beside its name, and
one field per element the template gives a value. A field is named as the
template names it, with its unit, the range the template allows and its
coded list. Fields the template marks as required say so.

An element that may hold one of several kinds of value has a field for each
kind, with the kind behind its name. It holds one of them: while one field has a
value the others take none. Clear it to fill another. This holds for the edit of
a composition too.

The context block names the composer (you), the facility (`site.organisation`)
and the language (the template's). **Start time** defaults to now and
**Setting** to *Other care*. **Commit composition** sends the form as a FLAT
document of the template, with the composer, the facility, the language, the
site's territory (`site.territory`), the setting and the start time as its
context (`POST /ehr/{ehr_id}/composition` with
`application/openehr.wt.flat+json` and `openehr-template-id`), and opens the
new composition. The viewer refuses a value of the wrong kind, a value outside
a coded list and a field the template does not have before the CDR is asked,
and writes no composition at a site without a territory. A refusal from the
CDR keeps your input and shows its status: `400` for a document it cannot
read, `403` for an account that may not write to the record, `409` for a
conflict and `422` for a composition the template refuses.

![The new composition form, built from the vital signs template](../img/composition-new.png)

[The same page in the dark theme](../img/composition-new-dark.png)

![A composition the template refuses, with the input kept](../img/composition-new-refused.png)

[The same page in the dark theme](../img/composition-new-refused-dark.png)

## A composition

A composition's name in the list opens that version at
`/patients/{ehr_id}/compositions/{version_uid}`, beside the record's twelve
latest compositions by month. Its line names the template, the category,
the start time and "Version 2 of 3". **Reading** shows the context (setting,
facility, composer, start time, language) and each entry with the values it
records, labelled by the cluster names that lead to them, then the template
and archetypes. **Document** shows the composition as canonical JSON, and
as XML, FLAT or STRUCTURED once you pick one, each read from the CDR in the
format its `Accept` names. The version is the CDR's `ORIGINAL_VERSION`
(ITS-REST 1.1.0, `GET /ehr/{ehr_id}/versioned_composition/{uid}/version/{version_uid}`).

**Versions** lists the revision history (`.../revision_history`) with each
version's commit time, committer and change type. Pick a version to see its
values beside the version before it, with what was added and removed, and
its envelope: signature, lifecycle state, change and attestations.

**Edit as a new version** on the latest version opens the form of the
composition's template at `.../{version_uid}/edit`, filled from the
version. Pick the change type, *Amendment* (the
form's first) or *Modification*, and say why the composition changes.
**Save** commits the next version with `If-Match` naming the version the form
showed, the change type and the reason as its audit details
(`PUT /ehr/{ehr_id}/composition/{versioned_object_uid}` with
`openehr-audit-details`). The reason
travels in a header, so it takes letters without accents, digits and
punctuation, and no double quote. When someone saved a newer version since
the form opened, the form keeps your input and says so; any other refusal
shows the CDR's status.

The new version is the stored composition, in canonical JSON, with only the
fields you change put into it:

- A field you leave alone is saved exactly as it was, and so is everything the
  form does not draw: links, mappings, feeder audits, participations, further
  entries of a list and the names the composition gives its nodes.
- A field you change gets a new value, and what the version said of the old
  one goes with it. The field lists that under its value, for example *A new
  value drops: normal status.*
- A stored status of a number (`<`, `≤`, `≥`, `>` or `~`) stands before the
  number as a choice of its own. It stays until you change it.
- A field you clear loses its value and what belongs to it. The entry stays, and
  so does the event with its time. The form says so under the field and names
  what goes, among it a group that is left empty. A value the template requires
  cannot be cleared.
- The entries, events and items keep the order they were stored in.
- A date or time with a time zone, and a date without its day, are edited as
  text: `2026-12`, `2026-12-23T14:30+01:00`. A text that is no date or time, or a
  date that does not exist, is refused.
- A decimal number is shown and typed the way your language writes it: `38.4` in
  English, `38,4` in Dutch. A mark of thousands, or the decimal mark of the
  other language, is refused.
- A value the form cannot carry is shown without a control, with the reason.
  That holds for multimedia, an interval, a duration with a fraction or below
  zero, a value outside the template's list, and an ordinal or a scale whose
  template does not number its values. The second of two fields the template has
  twice is locked as well, since a stored value does not say which one it is.
- The form draws the first of what repeats. When an item holds more stored
  values than the form shows, it says how many. They stay as they are.
- A version the form cannot read entry by entry is not opened for an edit.
  Correct it through the API.

![A composition edited as a new version, filled from the version](../img/composition-edit.png)

[The same page in the dark theme](../img/composition-edit-dark.png)

![A save refused because a newer version was saved, with the input kept](../img/composition-edit-stale.png)

[The same page in the dark theme](../img/composition-edit-stale-dark.png)

![A composition drawn as its sections and values](../img/composition.png)

[The same page in the dark theme](../img/composition-dark.png)

![A composition's canonical XML document](../img/composition-document.png)

[The same page in the dark theme](../img/composition-document-dark.png)

![The changes from version 1 to version 2 of a composition](../img/composition-versions.png)

[The same page in the dark theme](../img/composition-versions-dark.png)

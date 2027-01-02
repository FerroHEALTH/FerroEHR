# Patients

The patient list, at `/patients`, shows the records of the CDR, newest
first, with each subject's name, date of birth and sex. **Find a patient** on
the overview opens it, as does **Patients** under Records in the sidebar.

Each row shows:

- **Patient, Born and Sex:** read from the subject's `PERSON` in the CDR's
  demographic store. The date of birth and the sex are those of the CDR's own
  patient archetype; a person of another archetype shows a name alone. Of several
  names the one whose purpose is *legal*, *legal name* or *wettelijke naam* is shown,
  and a name these rules do not settle is never guessed.
  A record whose subject has no `PERSON` there, such as one under a pseudonym from
  an identity source, or whose `PERSON` is archived, says *No demographics*.
- **Subject:** the namespace and the subject id with all but its last four
  characters masked. **Reveal** reads the whole id from the EHR's
  `EHR_STATUS` (ITS-REST 1.1.0, `GET /ehr/{ehr_id}/ehr_status`) and masks it
  again after 15 seconds.
- **EHR id:** its first eight characters; the whole id is in the tooltip.
- **Created:** when the EHR was created, which orders the list.
- **Status:** *Queryable*, or *Not queryable*, *Not modifiable* or both as the
  current `EHR_STATUS` says. *Archived* stands beside it for an archived
  record you found by its EHR id.

The search box takes a part of a name, a date of birth (`1980-01-31` or
`31-01-1980`), a whole subject id or an EHR id, alone or together. The
search travels in a `POST` body, so no name, date of birth or identifier is
in an address, a browser history or a proxy log. A name is found as you
type it, with each word capitalised, in capitals and in small letters. A search
that finds more than 50 people shows the records of the 50 added last and asks for
more of the name or the date of birth.

A record that is archived, not queryable or under a restriction is in no list
and in no search by name, date of birth or identifier, and the count under the
list leaves it out. A line below the list says so under every list and every
search alike, so it never tells whether this search met one. Search for the EHR
id to find it: an archived or not queryable record shows its row, and a record
the CDR names to nobody opens its [legal marks](#legal-marks), where you can lift
a restriction. A patient you do not find can still have a record, so ask before
you make a new EHR.

**Status** above the list narrows it to the records that are *Not modifiable*, and
combines with a search. **View** hides or shows the columns past the name, all
shown at first.

The list is the CDR's [AQL](../using-the-api/resources.md#a-list-of-patients), run
with your own credential, and the page offers it to an administrator. The CDR
writes every page, search and reveal to its access log, with each record listed
and each `PERSON` shown.

Without that role you see no list. Enter an EHR id in the search box to open
its record; an id the CDR does not know, and one it does not show you, answer
alike.

![The patient list: each EHR with its patient, date of birth, sex, masked subject, EHR id, creation and status](img/patients.png)

[The same page in the dark theme](img/patients-dark.png)

![The patient list narrowed by a search for a name](img/patients-search.png)

[The same page in the dark theme](img/patients-search-dark.png)

![The patient list filtered to the records that are not modifiable](img/patients-read-only.png)

[The same page in the dark theme](img/patients-read-only-dark.png)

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

**Check** writes nothing. The viewer reads the file and draws what it found:
whether the file is an EHR Extract of a whole EHR, whether the CDR already holds
the EHR (`GET /ehr/{ehr_id}`) or a record of its subject (AQL), and whether every
template the compositions name is uploaded (`GET /definition/template/adl1.4` and
`/adl2`). It names the missing templates and never the content of the file. For a
file it cannot read, the other checks say *Not checked*. The import waits until
every check passes: upload a missing template, then check again. A different file
needs its own check.

**Import** sends the checked file to `POST {extensions}/message/import`,
which makes a new EHR from it, and opens the new record. Only now does the CDR
check each composition against its template. It stores one that does not pass as
well, and the viewer then says that some compositions did not pass a template or
hold codes nobody checked. The CDR may hold an EHR of the subject that the check
did not find, such as one that is not queryable: it then refuses the import and
stores nothing.

![The Import EHR Extract page with a file chosen](img/import-extract.png)

[The same page in the dark theme](img/import-extract-dark.png)

![The check before an import: what passed, and the compositions it would import](img/import-check.png)

[The same page in the dark theme](img/import-check-dark.png)

![A check before an import that failed: 2 of 3 checks passed, a template is missing, and the import button is disabled](img/import-check-failed.png)

[The same page in the dark theme](img/import-check-failed-dark.png)

## A record

A patient's name in the list, or **Open record** in its row's menu, opens
the record at `/patients/{ehr_id}`. Its header repeats the patient's name
beside its initials,
sex, date of birth with the age, masked subject id with **Reveal**, and the EHR id, with
the *Queryable* and *Modifiable* badges of its current `EHR_STATUS` and the
line that your view is logged. You see it on every record you may read, with no
administrator's role
([whom the record is about](../using-the-api/resources.md#whom-the-record-is-about)).
A record that is archived says so on every page, and so does one that was joined with
another patient's while nobody has decided whose the documents of that time are
([what holds of the whole record](../using-the-api/resources.md#what-holds-of-the-whole-record)).

A patient can have more than one record, as after a merge in the patient index.
Every page of such a record then says *This patient has another record* and links
to each one you may read, and an empty list adds that the other record may hold
something. Where the subject is a pseudonym that the patient's `PERSON` declares, the
CDR names the others itself
([the other records of a person](../using-the-api/resources.md#the-other-records-of-a-person)).
Elsewhere the viewer finds them with AQL, which leaves out an archived or not
queryable record, and a line under the tabs says so. A subject id that is no pseudonym is never
put in a request line.

Where the CDR holds no name for the subject, the header says *Name not known
here* and why, and keeps the namespace and the last characters of the subject
id. A person with several names of whom the CDR cannot tell the legal one is
headed *Several names held here*, and one whose name is held in pieces *Name held
in parts*, each with the reason. On a record you may not read it names the EHR id and nobody. An
administrator who opens the *Access*, *Access log*, *Care*, *Legal marks* or
*Status* tab of such a record reads *Patient not named*. Its tabs open the record's views: **Summary**,
**Compositions**, **Problems**, **Medication**, **Results**, **Directory**,
**Status**, **Contributions**, **Tags**, **Care**, **Access**, **Legal marks** and
**Access log**. On a phone the
tabs stay in one row that scrolls sideways; from a tablet up they wrap. Dates are
written day first in English ("16 Dec 2026") and in Dutch.

A date or time a record holds is written with the parts that were recorded and
no other (BASE 1.3.0 `Iso8601_date_time`): "May 2026" for a month, "18 Dec 2026,
10 h" for an hour without its minutes. A time with an offset states the local time where it was
recorded, so it keeps that clock, with the offset behind it where yours is
another at that moment: "10:42 UTC+02:00", or "08:15 UTC" for `+00:00`. A time
that ends in `Z` states an instant in UTC and not the local time (RFC 9557
section 2.2), so it is in your time zone, and pointing at it gives the text as
it is stored; a composition's page writes that text behind its start time. A
time recorded without an offset stands without one. A text that is no date of openEHR
stands as it was recorded, with "(not a readable date)" behind it. That holds for a
composition, a party, a relationship, a grant and a restriction alike. What the
CDR itself writes down, such as when a version was committed or a record was
read, is in your time zone.

Lists are in the order the CDR answers them, in which a partial time counts from
its first moment: "May 2026" as 1 May. No specification orders partial times:
our own design. A partial time is a span, so a chart leaves it out and says how
many it leaves out.

Before a page of a record is drawn, the viewer asks the CDR for its status
(`GET /ehr/{ehr_id}/ehr_status`). When the CDR refuses, because you may not
read the record or because its processing is restricted (GDPR Art. 18), the
page says so with the refusal's code and shows no part of the record: a
refused record is never drawn as an empty one. **Status**, **Care**,
**Access**, **Legal marks** and **Access log** show no recorded content, so an
administrator opens them on a record they may not read. For any other user,
**Status** and **Care** of a refused record show the same page as the rest.

Each list is read by AQL that names the EHR in the `openehr-ehr-id` header
(ITS-REST 1.1.0 Query API), so a record that is not queryable shows its
content too. The CDR leaves out of a query what you may not read and does not
say so, because the fact that a person restricted access must not be visible
to you (Regulation (EU) 2025/327 Art. 8). An empty list therefore reads "The
CDR returned no …" and every record carries the line that something may be
left out. A list shows at most its newest 200 entries (500 laboratory
results) and says when the record holds more.

### Open a refused record on a reason

When no care relationship of yours covers a record, the page asks for a
purpose of use, from the list the CDR accepts
(`GET /ferroehr/rest/extensions/v1/access/purposes`), and for your reason in
1 to 1000 characters. **Open for 15 minutes** sends both with every request
for that record, in the headers the CDR names, and with no other request.
The access policy decides whether they open the record and whether the
purpose is an emergency ([Justified access outside the care
relationships](../access-control.md#justified-access-outside-the-care-relationships)).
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

On the **Summary**, **Vital signs** leads with the latest reading of each vital sign of the
patient, each read by AQL ordered by its event time:
blood pressure (`openEHR-EHR-OBSERVATION.blood_pressure`, `at0004` over
`at0005`), pulse (`pulse`, `at0004`), temperature (`body_temperature`,
`at0004`), respiration (`respiration`, `at0004`), SpO₂
(`pulse_oximetry.v1`, `at0006`) and consciousness (`acvpu.v1`, `at0004`),
with the time of the latest reading and the NEWS2 total score
(`news2.v1`, `at0028`) when the record holds one. A value is flagged
*High* or *Low* by the normal status it carries (RM 1.2.0
`DV_ORDERED.normal_status`); the viewer computes no flag of its own.
A unit is written by the display name the value itself carries
(`DV_QUANTITY.units_display_name`), else by the UCUM code the CDR stores, such as
`mm[Hg]`. A value stored
as a bound shows it, for example "< 5" (`DV_QUANTIFIED.magnitude_status`). A magnitude has
the decimals it was stated with (`DV_QUANTITY.precision`): 5 with precision 1 is
"5.0". Where the record states none, the page adds none, and it never rounds a
value. **Trends** opens the
Results tab.

An entry can be about another person than the patient, such as a foetus or a
donor (RM 1.2.0 `ENTRY.subject`); it is never the patient's vital sign, and
every list marks it "About foetus (Foetus 1), not
the patient". An interval event gives a
sum over its width, such as a mean over a day
(`INTERVAL_EVENT.math_function` and `width`). The strip takes the latest actual
value among the ten latest readings, and only without one the latest interval,
which then reads "Mean over 24 hours".

The **Summary** shows the record's four latest compositions with their
composer and start time, beside three lists read by AQL with the EHR id as
the query's one parameter (ITS-REST 1.1.0, `POST /query/aql`). The allergies stand
first, so they are in sight when the record opens:

- **Problems:** `openEHR-EHR-EVALUATION.problem_diagnosis.v1`, the name
  (`at0002`) and the onset (`at0077`).
- **Medication:** `openEHR-EHR-INSTRUCTION.medication_order`, the
  medication item (`at0070`), the directions (`at0009`) and the route
  (`at0091`).
- **Allergies and intolerances:**
  `openEHR-EHR-EVALUATION.adverse_reaction_risk` in version 1 or 2, the
  substance (`at0002`), the manifestation of a reaction and the status
  (`at0063`, and `at0130` of version 2), each with the date of its composition.

A record can also state that something is not there or not known. The summary shows
such a statement in the words of its author, with its date, and does not judge it:

- A statement that excludes adverse reactions
  (`openEHR-EHR-EVALUATION.exclusion_global.v1`, `at0002` named by `at0007`) stands in
  the card of the allergies, under those the record holds. Read its words: "No known
  environmental allergies" says nothing of a medicine. An exclusion of one substance
  (`EVALUATION.exclusion_specific.v1`) is not shown there; the composition's page shows it.
- A statement that information is not available (`openEHR-EHR-EVALUATION.absence`)
  has no code for what it is about, so the card **Stated as not available** lists every
  one of them, with its reason.

A card of the allergies without an allergy and without a statement says that the CDR
returned neither. That is no statement that the patient has none: nobody may have asked,
and the CDR does not tell that it left out what you may not read.

An entry is read in these major versions of its archetype. Each keeps the values the
page shows under the same node ids, but for the allergies as told above:

| Archetype | Versions read |
|---|---|
| `INSTRUCTION.medication_order` | 0, 1, 2 and 3 |
| `ACTION.medication` | 0 and 1 |
| `EVALUATION.adverse_reaction_risk` | 1 and 2 |
| `EVALUATION.exclusion_global` | 1 |
| `EVALUATION.absence` | 1 and 2 |
| `EVALUATION.problem_diagnosis` | 1 |
| `OBSERVATION.blood_pressure`, `body_temperature`, `respiration` | 1 and 2 |
| `OBSERVATION.pulse` | 0, 1 and 2 |
| `OBSERVATION.pulse_oximetry`, `acvpu`, `news2`, `laboratory_test_result` | 1 |

The drafts `problem_diagnosis.v0` and `laboratory_test_result.v0` are not read, though
published templates use them, and neither is the older `EVALUATION.adverse_reaction.v1`.
A composition with such an entry is in the composition list, and its own page shows it.

A problem's onset reads "Since" with its day, month or year. A list the CDR
refuses shows its status beside the others. **All** beside the recent
compositions opens the record's composition list.

A version its author has not finished is a draft (RM 1.2.0 common, "Version
Lifecycle"): it can be partial and is not reviewed. Every list of a record that
shows an entry or a composition of one marks the row **Draft**, or **Abandoned
draft** when it was given up. A draft over a finished version takes its place in
every list, so the summary names such drafts at the top, each with a link to the
latest finished version.

![A record's summary: the allergies, the latest vital signs with their NEWS2 score, the recent compositions, the problems and the medication of an invented patient](img/record-summary.png)

[The same page in the dark theme](img/record-summary-dark.png)

![A record whose subject this CDR holds no person for: the header says that the name is not known, why, and the subject's namespace with the last characters of the id](img/record-nameless.png)

[The same page in the dark theme](img/record-nameless-dark.png)

## Compositions

The **Compositions** tab at `/patients/{ehr_id}/compositions` lists every
composition of the record, newest first, with its name, template, composer,
start time and version, 25, 50 or 100 to a page. Narrow it by a part of the
name and by the **Template** and **Composer** filters, which offer the values
the record's compositions hold, and **The patient**. A narrowing travels in a `POST` body, so no
name reaches an address. Each page is three AQL queries with the EHR id and
every filter value as parameters (ITS-REST 1.1.0, `POST /query/aql`): the
page, the count of the narrowed list, and the values of each filter. **Copy
version id** in a row's menu puts the composition's version id on the
clipboard.

The composer is **The patient** for a document the patient wrote (`PARTY_SELF`),
and the relationship with the name for one a representative wrote, such as
"mother (Robin Sample)" (`PARTY_RELATED`). The summary, the problems and the
medication orders say it the same way.

![A record's compositions, newest first, with their template, composer and time](img/record-compositions.png)

[The same page in the dark theme](img/record-compositions-dark.png)

![A record's compositions narrowed by template](img/record-compositions-narrowed.png)

[The same page in the dark theme](img/record-compositions-narrowed-dark.png)

## A new composition

**New composition** above the list opens a form at
`/patients/{ehr_id}/compositions/new`. Pick one of the CDR's ADL 1.4
templates and the viewer builds the form from its operational template
(ITS-REST 1.1.0, `GET /definition/template/adl1.4/{template_id}`): one card
per entry, under the names of the sections around it, and one field per element
the template gives a value. A field is named as the
template names it, with its unit, the range the template allows and its
coded list. Fields the template marks as required say so. A template that the
access policy keeps your role from writing is not in the list, and the form
names it.

Select the name of an entry to open or fold its card. An entry the template does
not ask for starts folded when it holds nothing, so a problem, the exclusion of
one and "Absence of information" stand apart, and you open the one you mean. A
folded entry that holds a value says "Filled in". The form of a new version, a
draft and a change in a contribution draws its entries the same way.

When the viewer refuses values, the form lists each of them with its sections,
its entry and its field. Select one to go to it; its card opens. A contribution
opens the first change with a refused value.

An element that may hold one of several kinds of value has a field for each
kind, with the kind behind its name. It holds one of them: while one field has a
value the others take none. Clear it to fill another. This holds for the edit of
a composition too.

The context block names the composer (you, by the name the CDR knows you by), the facility (`site.organisation`)
and the language (the template's). **Start time** defaults to now.
**Setting** starts empty, so pick where the care took place; it is filled in only
when the template allows a single setting. **Commit composition** sends the form as a FLAT
document of the template, with the composer, the facility, the language, the
site's territory (`site.territory`), the setting and the start time as its
context (`POST /ehr/{ehr_id}/composition` with
`application/openehr.wt.flat+json` and `openehr-template-id`), and opens the
new composition. The viewer refuses a value of the wrong kind, a value outside
a coded list and a field the template does not have before the CDR is asked,
and writes no composition at a site without a territory. A refusal from the
CDR keeps your input and shows its status: `400` for a document it cannot
read, `403` for a write the access policy does not let you make, `409` for a
conflict and `422` for a composition the template refuses. For a `422` the form
marks each value the CDR names, and names a refused place it has no field for.

![The new composition form, built from the vital signs template](img/composition-new.png)

[The same page in the dark theme](img/composition-new-dark.png)

![A composition the template refuses, with the input kept](img/composition-new-refused.png)

[The same page in the dark theme](img/composition-new-refused-dark.png)

## Problems and medication

The **Problems** tab lists every problem and diagnosis of the record
(`openEHR-EHR-EVALUATION.problem_diagnosis.v1`), newest first, with its code,
onset, severity and the composer who recorded it. It says where a problem
stands as far as the record says it, and nothing more:

- **Open:** no end is recorded, or the problem came back (*Relapsed*) or is *In
  remission*. A problem reads *Active* only where its status
  says that it is active or current
  (`openEHR-EHR-CLUSTER.problem_qualifier`), and *No end recorded* else.
- **In the history:** past or inactive by its status, or without a status or an
  end date in a section that is coded as the history of past illness
  (LOINC `11348-0`, by the section's name or a mapping of it).
- **Ended:** resolved, by its status or by a date alone, or refuted.
- **All.**

What the status says wins over the date in `at0030`, which holds a resolution or
a remission: a cancer that came back after a dated remission stands among the
open problems, with that date under its state.

Under its name each problem shows the section its author filed it under, such as
In "Past History of Illnesses". The words of a heading alone decide nothing:
"Current & Past Medical History" holds both, so you judge it yourself.

The **Medication** tab lists every medication order
(`openEHR-EHR-INSTRUCTION.medication_order`) with its dose and timing,
route, period and prescriber, and where it stands. That is what the latest
`ACTION` on it says (RM 1.2.0 `ISM_TRANSITION.current_state`): cancelled,
aborted, completed, expired, postponed or suspended, with its careflow step and
date. Without one it is stopped once its stop has passed, expired once
`INSTRUCTION.expiry_time` has, and active else. A partial stop or expiry has passed when
its last part has, so "2026-12" ends with December, and one that cannot be read
reads "State not known". An action names its order by
`instruction_details`; where it names a composition with several orders and not
which, those read "State not known", and actions that name no order at all are
counted above the list. An action in a draft settles
nothing: its order reads "State not known", with the mark of the draft. An order that ended keeps its row. A section never says
where an order stands, and is shown beside it: a heading "History of medication
use" is that of the current medication in HL7's patient summary. Each name opens the composition that holds it. On the
summary, the Problems and Medication cards show the open problems, the active
orders, and the orders that are halted or whose state is not known as such, a
count line such as "3 open, 1 in the history, 5 ended" and an **All** link to the
tab. An allergy that its status calls refuted or resolved is not among the
others: it stands under them, on a line that opens with "Ruled out" or "No longer
active".

![A record's active problems](img/record-problems.png)

[The same page in the dark theme](img/record-problems-dark.png)

![A record's resolved problems](img/record-problems-resolved.png)

[The same page in the dark theme](img/record-problems-resolved-dark.png)

![A record's medication](img/record-medication.png)

[The same page in the dark theme](img/record-medication-dark.png)

## Results

The **Results** tab at `/patients/{ehr_id}/results` reads every analyte of
the record's laboratory results
(`openEHR-EHR-CLUSTER.laboratory_test_analyte.v1` inside
`openEHR-EHR-OBSERVATION.laboratory_test_result.v1`), newest first, with one
AQL query. The analytes are listed with their latest value and flag; pick one
to see its results over time, each a mark at its own moment, with the normal range as
a band between its two limits (a dashed line where it has one), and a table of each result with its time, value, flag and
receiving laboratory. Units are written as on the Summary. The flag is the normal status the value carries or,
when it carries none, its place against the normal range it carries
(RM 1.2.0 `DV_ORDERED.normal_range`). Each result's time opens the
composition that holds it. On a phone the picked result comes into view, and **Back to
the list** returns to the analytes.

A result with a bound shows it, such as "< 5 ng/L", and is flagged from the
normal range only when every value it can be lies outside it. The chart joins
values of one unit. A bounded result has an open mark with a stroke towards the
side the real value lies on, and dashed lines to its neighbours
(RM 1.2.0 `DV_QUANTIFIED.magnitude_status`). A mean over an interval stands in
the table only, and the line under the chart counts what it leaves out.

The chart opens on the shortest period that holds the five latest results: 7,
30 or 90 days or a year, counted back from the newest, or all of them. The line
under it says how many older results lie outside that period, and the table
lists every result. No specification governs this: our own design, so that a
result of weeks ago does not press the latest ones together.

A result that is a text, a coded text, an ordinal or a proportion shows as that, and an absent one with the reason the
laboratory gave. A value the tab cannot write reads "In the composition".

![A record's laboratory results, with C-reactive protein over time against its reference range](img/record-results.png)

[The same page in the dark theme](img/record-results-dark.png)

![A record's potassium results](img/record-results-potassium.png)

[The same page in the dark theme](img/record-results-potassium-dark.png)

## A composition

A composition's name in the list opens that version at
`/patients/{ehr_id}/compositions/{version_uid}`, beside the record's twelve
latest compositions by month. Its line names the template, the category,
the start time and "Version 2, the newest is 3". **Reading** shows the context (setting,
facility, location, composer, start and end time, language, territory,
participations and other context) and each entry with the values it
records, labelled by the names that lead to them. An entry stands under the
section its author filed it in, as nested as it is stored, with the links and
the source of the section (RM 1.2.0 `SECTION`), and a comparison names the
sections of each line. Then follow the template
and archetypes. An entry about another person, or an action that is cancelled,
planned or otherwise not carried out, says so before its values. Each event has
its time, and each value of an interval what it sums up. A date or a time inside a value is written as on the other pages, with its seconds
where they were recorded, and pointing at it gives the text as it is stored; a comparison of two
versions shows that text where two dates read the same and are stored otherwise. The state of the
patient, the protocol, who gave the information, the timing of an order, links
and the source system stand as lines of their own. A quantity has its bound and its unit, as on
the Summary. **Document** shows the composition as canonical JSON, and
as XML, FLAT or STRUCTURED once you pick one, each read from the CDR in the
format its `Accept` names. The version is the CDR's `ORIGINAL_VERSION`
(ITS-REST 1.1.0, `GET /ehr/{ehr_id}/versioned_composition/{uid}/version/{version_uid}`).
One received from another system is an `IMPORTED_VERSION` (RM 1.2.0 common), and
a line under the name says so: "Received from" that system, when and by whom it
was committed there, and when and by whom it was stored here. **Versions** shows
the same in the envelope.

**Versions** lists the revision history (`.../revision_history`) with each
version's commit time, committer and change type. Pick a version to see its
values beside the version before it, with what was added and removed, and
its envelope: signature, lifecycle state, change and attestations.

A version of a received composition that is changed here gets a number on a
branch, such as v1.1.1 (BASE 1.2.0, `VERSION_TREE_ID`), and is compared with the
version it was made from. When a later version is received, it is the newest one
and may lack that change. The composition's page then says so and opens the
change, until a version names it as the one it was made from. The summary, the problems,
the medication, the results and the list of compositions say it too, since each
reads the newest version alone.

**Edit as a new version** on the latest version opens the form of the
composition's template at `.../{version_uid}/edit`, filled from the
version. Pick the change type, *Amendment* (the
form's first) or *Modification*, and say why the composition changes.

**State of the new version** names the lifecycle state it is saved in (RM common,
"Version Lifecycle"). It starts on the state the version has, so a draft
(*Incomplete*) stays a draft until you pick *Complete*. The list holds the states
the version may go to: a complete one may become a draft or *Inactive*, and a
draft may be *Abandoned*. An inactive or abandoned version cannot stay so once
you edit it, so the form asks for the state.
The forms of a party, the EHR status, the directory and the access settings keep
the state in the same way. They show this field only over a version that is not
complete.

**Save** commits the next version with `If-Match` naming the version the form
showed, the state, and the change type and the reason as its audit details
(`PUT /ehr/{ehr_id}/composition/{versioned_object_uid}` with
`openehr-version` and `openehr-audit-details`). The reason
travels in a header, so it takes letters without accents, digits and
punctuation, and no double quote. When a newer version was saved since
the form opened, the form keeps your input and says so; any other refusal
shows the CDR's status. When the CDR committed your save and only its answer was
lost, the viewer sends it again, finds your own version in the revision
history, compares its content, change type and reason with what you sent, and says that it is saved. The status,
the directory, the access settings, a party and a care relationship do the
same.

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
  cannot be cleared, except in a draft, which may lack it until it is completed.
- The entries, events and items keep the order they were stored in.
- A date or time with a time zone, and a date without its day, are edited as
  text: `2026-12`, `2026-12-23T14:30+01:00`. A text that is no date or time, or a
  date that does not exist, is refused.
- A decimal number is shown and typed the way your language writes it: `38.4` in
  English, `38,4` in Dutch. A mark of thousands, or the decimal mark of the
  other language, is refused.
- A number is stored with the decimals you type, as its precision: `5.0` states one
  and shows as `5.0` again. A whole number states none, unless the template takes
  whole numbers alone. More decimals than the template takes are refused. With
  fewer than it expects the form says so and stores no precision, and it never adds
  a zero. A proportion states a precision when both its numbers have the same
  decimals; the 100 of a percentage does not count. A new composition and a
  contribution do the same.
- A value the form cannot carry is shown without a control, with the reason.
  That holds for multimedia, an interval, a duration with a fraction or below
  zero, and an ordinal or a scale whose template does not number its values. The second of two fields the template has
  twice is locked as well, since a stored value does not say which one it is.
- A stored value can be one its template does not allow, such as a code outside
  the list or of another terminology. The field shows it, says so, and takes a
  listed value or none. The form never replaces it by itself. The CDR judges the
  whole composition, so it can refuse a save that leaves such a value, and the
  form then names the field.
- A new entry needs what only you can state: the narrative of an instruction,
  the state of an action, the width of an interval event. The form names the
  field that is missing.
- A version that is no draft states the `archetype_details` of each entry. A
  draft may lack them, and no field asks for them: they follow from the
  entry's archetype.
- The form draws the first of what repeats. When an entry holds more stored
  values than the form shows, its card says how many. They stay as they are.
- A version the form cannot read entry by entry is not opened for an edit.
  Correct it through the API.

![A composition edited as a new version, filled from the version](img/composition-edit.png)

[The same page in the dark theme](img/composition-edit-dark.png)

![A save refused because a newer version was saved, with the input kept](img/composition-edit-stale.png)

[The same page in the dark theme](img/composition-edit-stale-dark.png)

![A draft edited as a new version: the state stays Incomplete until another is picked](img/composition-edit-draft.png)

[The same page in the dark theme](img/composition-edit-draft-dark.png)

![An inactive version edited: the form asks for the state of the new one](img/composition-edit-inactive.png)

[The same page in the dark theme](img/composition-edit-inactive-dark.png)

![A temperature with two decimals, refused because the template takes one](img/composition-edit-decimals.png)

[The same page in the dark theme](img/composition-edit-decimals-dark.png)

![A composition drawn as its sections and values](img/composition.png)

[The same page in the dark theme](img/composition-dark.png)

![A composition's canonical XML document](img/composition-document.png)

[The same page in the dark theme](img/composition-document-dark.png)

![The changes from version 1 to version 2 of a composition](img/composition-versions.png)

[The same page in the dark theme](img/composition-versions-dark.png)

## Directory

The **Directory** tab at `/patients/{ehr_id}/directory` draws the record's
folder tree, each folder with the number of its own references. Select a
folder to list its references: each composition by name, with its template and
its commit time. A reference to anything else shows its id. **Show one folder
by path** takes the folder names from the root, such as
`/Episodes/Admission 16 Dec 2026`. The address names the selected folder by
its position in the tree, so no folder name reaches a URL.

**Directory versions** lists the versions, newest first. Open an older one to
read it, or **Restore** it: the viewer writes its folders back as a new
version, and the versions in between stay.

![The Directory tab: the folder tree, the references of one folder and the directory versions](img/record-directory.png)

[The same page in the dark theme](img/record-directory-dark.png)

**Edit the directory** opens the editor. Add a top folder or a subfolder,
rename a folder, or remove it with everything below it. Drag a folder to move
it, or use the menu on its handle. References move with their folder, and
removing a folder never deletes a composition. Give a reason and save: the CDR
commits one new version, and refuses it when someone saved a newer one since
you opened the editor.

![The directory editor: each folder with its name, its handle and its buttons, and the reason for the new version](img/record-directory-edit.png)

[The same page in the dark theme](img/record-directory-edit-dark.png)

The reads and writes are ITS-REST 1.1.0's `GET` and `PUT` on
`/ehr/{ehr_id}/directory`; the versions are read with AQL.

## Status

The **Status** tab at `/patients/{ehr_id}/status` shows the record's current
`EHR_STATUS`: whether it is queryable and modifiable, the subject masked with
**Reveal**, the EHR id, when and in which system the EHR was created, and
its other details, each by name and value. The CDR masks the subject
for each reader of the record; for a record whose patient it does not name the page
says that there is a subject and that it is not shown. A version the person committed
names *The patient*, and one a representative committed *A representative of the
patient*. Below it, **Versions** lists every version of the status,
newest first, with its commit time, committer and the reason given for the
change (ITS-REST 1.1.0, `GET /ehr/{ehr_id}/ehr_status`,
`.../versioned_ehr_status/revision_history` and `GET /ehr/{ehr_id}`).

![A record's Status tab: the current EHR status with its facts, and its versions with commit time, committer and change](img/record-status.png)

[The same page in the dark theme](img/record-status-dark.png)

**Edit status** opens a sheet with the two switches, the subject namespace,
a new subject id and the reason for the change. The page never receives the
stored subject id: leave the field empty to keep it. A stored subject keeps a
namespace, so an emptied one is refused. **Save** commits the
next version with `If-Match` naming the version the sheet showed and the
reason as the version's audit description, change type modification
(`PUT /ehr/{ehr_id}/ehr_status` with `openehr-audit-details`). The reason
travels in that header, so it takes letters without accents, digits and
punctuation, and no double quote. When a newer version was saved since
the sheet opened, the sheet keeps your input and says so; any other refusal
shows the CDR's status.

![A record's status: queryable, modifiable and its subject](img/record-status.png)

[The same page in the dark theme](img/record-status-dark.png)

![The form that changes a record's status](img/record-status-edit.png)

[The same page in the dark theme](img/record-status-edit-dark.png)

![The confirmation that the record's status is saved](img/record-status-saved.png)

[The same page in the dark theme](img/record-status-saved-dark.png)

## Contributions

The **Contributions** tab at `/patients/{ehr_id}/contributions` lists the
record's contributions of the last 30 days, newest first: each one's commit
time, committer, change type and the versions it commits, named by the
composition they hold or as the EHR status, the access settings or the
directory, with their count. A chart above the list counts them per day.
Filter the list by text, and narrow it by **Change type** and
**Committer**; the filtering runs in your browser, so no name reaches an
address. The list and the composition names are one AQL query each over the
record's versions of the window, and each contribution's versions are ITS-REST
1.1.0's `GET /ehr/{ehr_id}/contribution/{uid}`. One you may not open is left out, such
as the one that created the record when you may not read its access settings. A
window with more than 200
contributions lists the newest 200, draws its chart from the oldest of those and
says so.

![A record's contributions of the last 30 days](img/record-contributions.png)

[The same page in the dark theme](img/record-contributions-dark.png)

![A record's contributions narrowed to one change type](img/record-contributions-narrowed.png)

[The same page in the dark theme](img/record-contributions-narrowed-dark.png)

### Commit several changes

**Commit several changes** opens `/patients/{ehr_id}/contributions/new`, where
you stage changes and commit them as one contribution, which the CDR takes
whole or not at all. **Stage a change** offers a new composition, in the form
its template builds, a new version of one of the record's 50 newest
compositions, in its form filled from the version it replaces, and a change of
the EHR status. Your browser holds the staged changes until you commit; the
viewer's server keeps none, so leaving the page drops them. Select a staged
change to see what it writes, **Edit** it, or remove it. While a change is open
and not staged, the commit waits for you to stage it or cancel it.

Give a description and the change type for the audit, and commit. The
description is written to the contribution's audit and to each version's. When
a newer version of one of them was saved since you staged it, the CDR
refuses the contribution with a `412`. This and every other refusal commits
nothing and keeps every staged change. When the CDR refuses one of the changes,
the page says which one, with the names of the nodes the refusal is about, and
marks each field whose stored value the template does not allow.

The write is ITS-REST 1.1.0's `POST /ehr/{ehr_id}/contribution`. Each new
version names the version it replaces. The committer the viewer states is your
login at the provider. When you sign in with a CDR account it is the person the CDR
knows that account as, or your user name when it knows none. The CDR checks it
against the caller.

## Tags

The **Tags** tab at `/patients/{ehr_id}/tags` lists every item tag of the
record: its key, its value and the object it is on, a composition by its name
or the EHR status, with the version number when the tag is on one version
rather than on the versioned object. The tag's path inside the object is an
optional column under **View**. Filter the list by key or value and by
**Tagged object**; the filtering runs in your browser. A tag names its object
by uid alone (RM 1.2.0, `ITEM_TAG.target`), so the page reads the EHR's
references and the names of the record's compositions with one AQL query, and
when either read fails the list shows that failure instead of a guess.

**Set a tag** opens a dialog: choose the composition or the EHR status, then
a key of letters, digits, dot and hyphen and an optional value. The tag goes
on the versioned object, so it stays across versions, and it commits no
version. Setting a key the object already carries without a path replaces
that tag. When someone else tags the same object at the same moment, both tags
stay. Each row's **Remove tag** removes every tag under its key from its
object after you confirm. The reads and writes are ITS-REST 1.1.0's item tag
resources: `GET /ehr/{ehr_id}/tags`, and `GET`, `PUT` and `DELETE` on
`/ehr/{ehr_id}/composition/{uid_based_id}/tags` and
`/ehr/{ehr_id}/ehr_status/{uid_based_id}/tags`. A refusal shows the CDR's
status.

![A record's Tags tab: each tag's key and value, what it is on and the object, with the filter by key or value and by tagged object](img/record-tags.png)

[The same page in the dark theme](img/record-tags-dark.png)

![The confirmation before a tag is removed](img/record-tags-remove.png)

[The same dialog in the dark theme](img/record-tags-remove-dark.png)

**Delete EHR…** in the header's More menu asks you to type the first eight
characters of the EHR id, then deletes the EHR and everything it holds for
good (ITS-REST 1.1.0 Admin API, `DELETE /admin/ehr/{ehr_id}`). It needs the
CDR's admin API (`api.admin`) and, with `[authz.rbac]` on, the admin role; a
refusal shows the CDR's status on the record. **Copy EHR id** puts the whole
id on the clipboard.

![The dialog that deletes an EHR once you type the first eight characters of its id](img/delete-ehr.png)

[The same page in the dark theme](img/delete-ehr-dark.png)

## Access

The **Access** tab at `/patients/{ehr_id}/access` shows the person's access
settings, the record's `EHR_ACCESS`: each directive with its kind (a
consent, restriction, opt-out or delegation), whether it permits or denies,
what the rule says and whether an emergency overrides it, and the rule that
holds where no directive applies. A rule is written as on the
[access policy](access.md): whom it names, the operations, the data, the
purposes and the period it covers, its exceptions, and the names of what the
page does not draw. Where the controller marked the record or keeps a party
out of it, a card says so to the readers the CDR answers that to. Below it,
**Versions** lists every version of the settings. The CDR shows the settings
only to the parties that may commit them, and settings of another scheme are
named and not drawn (`GET /ehr/{ehr_id}/ehr_access` and
`.../versioned_ehr_access/revision_history` below the extensions path).

![The Access tab: three directives with their kind, effect, coverage, names, period and emergency override, and the versions of the settings](img/record-access.png)

[The same page in the dark theme](img/record-access-dark.png)

**Edit settings** opens the form that commits the next version on the
person's instruction. Rename a directive, switch its emergency override,
remove it, or **Add a directive**: a new directive covers the whole record
and binds everyone, with its kind, its effect and an optional period from
one day to another in the site's time zone. A restriction and an opt-out
always deny. Every other part of a kept directive stays as stored. The
**Note** is the version's audit description. **Commit version N** sends the
settings as a contribution over the version the form showed, change type
modification (`POST /ehr/{ehr_id}/contribution`). When someone
committed newer settings since the form opened, the form keeps your input
and says so; any other refusal shows the CDR's status.

![The access settings form: the directives with their names, one removed and one added, and the note](img/record-access-edit.png)

[The same page in the dark theme](img/record-access-edit-dark.png)

## Care

The **Care** tab at `/patients/{ehr_id}/care` lists the care relationships of
the record's subject: each carer with the care role, the period, the path the
carer holds it by (direct or through the team) and its state. The list opens
on the relationships live today. Choose another day under **Live on**, or turn
on **Ended ones too** for every relationship. A record whose status names no
subject has none, and neither has one whose subject is no `PERSON` you may read.
The list is AQL over the relationships of that `PERSON`
(`FROM VERSION v CONTAINS PARTY_RELATIONSHIP r WHERE r/source/id/value = $person`),
and each carer's name comes from the Demographic API. The subject id stays on the
server.

A relationship past its end can still give access, for as long as the access
policy's `relationship_grace` says. The list keeps such a relationship and marks
it *Ended*, with *Access until* and the last day. When you may not read the policy, it
reads *Ended* and the page says that it cannot tell. A relationship that names an
episode of care reaches only that episode's data, and the page names the episode.
An end that is only a month or a year counts to its last day, as in the CDR. One
whose period is no date, or that is stored as out of use, gives no access.

![The Care tab: two live care relationships with their carer, care role, period, path and state](img/record-care.png)

[The same page in the dark theme](img/record-care-dark.png)

![The Care tab with the ended relationships shown too](img/record-care-ended.png)

[The same page in the dark theme](img/record-care-ended-dark.png)

**Add a care relationship** opens a sheet. Search the carer, a person, a group
or an organisation, by a part of its name or its whole identifier; the
record's own subject is left out. Choose the care role, search the
organisation in whose care the relationship is, and set the first day. A
relationship without a last day stays open. The viewer commits it as a
contribution (`POST /demographic/contribution`) whose source is the `PERSON` the
record is about.

![The sheet that adds a care relationship: the carer, the care role, the provider and the period](img/record-care-add.png)

[The same page in the dark theme](img/record-care-add-dark.png)

The care roles are the members of the value set the access policy binds for
`care_role`, else HL7's `v3-ParticipationType`. The viewer asks your
FHIR terminology server for them itself (`ValueSet/$expand`), at the address
`[terminology.endpoint] url` of its configuration names
(`FERROEHR_VIEWER__TERMINOLOGY__ENDPOINT__URL`). Without one the sheet offers *Participation* (`PART`)
only, and says at the field which value set an administrator has to load. The
terminology overlay, the hosted sandbox and the Helm chart load HL7's. The CDR checks every role against the bound value set when it commits,
and a refusal shows its status with what you entered kept.

A carer's name opens the relationship at `/patients/{ehr_id}/care/{uid}`: the
carer, the care role, the provider, the period, the path and the state, with
every version and who committed it. From there you change, end or remove it.
Each write is a contribution that names the version the page was drawn from, so a relationship someone
else changed meanwhile is refused and nothing is overwritten.

- **Change** saves a new role or period as the next version. A part you leave as
  it is goes back to the CDR as it was, with what the form does not show, such as
  the mappings of a role. A change and an end keep the lifecycle state too, and
  one stored as inactive or abandoned is not changed here. The last day belongs to the period. An empty one
  leaves the end to the access policy, which gives a default end, keeps the
  period open or asks for a last day; the form then says so at the date.
- **End** closes the period today and leaves today out of it, so the carer loses
  the access from that moment on. Time the access policy allows after an end (its
  grace) still runs. The CDR judges the day in UTC. One that began today ends
  today too, with no day left in its period. A relationship that has not begun
  cannot be ended. If the CDR refuses an end, the page says that the carer still
  has access and points to **Remove**.
- **Remove** takes away one written by mistake, as a version of the change type
  `deleted`. The CDR keeps its earlier versions.

## Export

**Export as EHR Extract** in the header's More menu saves the record as one
JSON file: a canonical `EXTRACT` with every versioned object of the EHR,
latest versions only (`GET /message/export/{ehr_id}`, FerroEHR's extension).
The export serves the patient's right to a copy of their data and to
portability (GDPR Art. 15(3) and Art. 20; EHDS Regulation (EU) 2025/327
Art. 3). The file opens in **Import an EHR Extract** on another FerroEHR. A
refusal shows the CDR's status on the record.

## An archived record

Whoever runs the CDR archives a record and restores it, with `ferroehr archive`.
The lists of a record are AQL, and AQL does not read archived content
([Archiving](../operations-admin-apis.md#archiving)). So **every page of an
archived record says that it is archived, since when, and which command restores it**. An empty list
says that archived content is not shown. No page counts what it cannot list, and
a composition the **Directory** or the **Legal marks** cannot name says that the
record is archived, with its id. The record reads *Archived* among its badges,
and *Queryable* and *Modifiable* are left out, since no query finds the archived
content; *Not queryable* and *Not modifiable* stay. A write to an archived record
brings part of it back, which the notice says. The notice then stays until the
record is restored, because its lists look complete and are not. Everyone who may
read the record sees the notice, with no administrator's role.

## Access log

The **Access log** tab at `/patients/{ehr_id}/access-log` lists who accessed
the record, newest first, as the CDR recorded it: when,
the accessor with their kind, roles and organisation, the action, what the
access reached and its outcome, marked **Justified** or **Emergency** when it
stood on an access justification or emergency access. The log holds a reference
to the accessor, and the viewer shows the name of each party you may read; an
access without a name says why there is none. Narrow the list by
**Action**, **Outcome**, **Accessor** and **Ground** in your browser, so no
name reaches an address. The person's own reads of their log are left out
until you switch on **Include the person's own reads**; the line under the list
says how many of the accesses it shows, and an empty list says whether the
filters or the person's own reads are the reason. An entry whose
retention ended shows as removed, with the date. **Open** shows one entry:
what happened, with the purpose, the ground, the operation, the client and
the request id, and the items it reached with their template and version.
The page never shows a justification's reason, a query's text, the name of a
stored query or the credential's subject.

The page reads the log with AQL over `ACCESS_LOG_ENTRY`, the class of the draft
access log package (`docs/specifications/access-log`). The CDR serves it to the
person, their representative and a reviewer, and records each read of it in the log
itself, so opening this page is logged.

The tab opens on the last 30 days. **Period** offers the last 90 days, the last
year and everything the CDR holds, and **Own period** any two days, whole days
in the site's time zone. A person has the right to know who accessed their data
for at least three years after each access (Regulation (EU) 2025/327, EHDS,
Art. 9). The address holds the period and no name.

The CDR answers at most 1000 accesses at once and no total. A longer period
comes in parts of 1000, with **Older accesses** and **Newer accesses** between
them; the page says which part it shows and whether older ones can follow. Every
part ends at the moment you opened the period, so an access recorded since does
not shift the others. The filters narrow the part on the page, and the page says
so.

**Export the whole log** saves every entry since the record began, not the last
30 days alone, as JSON. Each entry is what the CDR answers you, unchanged, so it
also holds what the page leaves out, such as the reason of a justified access.

![The Access log tab: the accesses of the last 30 days with their accessor, action, what they reached and their outcome, one justified and one emergency access marked](img/record-access-log.png)

[The same page in the dark theme](img/record-access-log-dark.png)

![One entry of the access log: what happened, with the accessor, role, organisation, ground, purpose, action, client and request id, and the item it reached](img/record-access-log-entry.png)

[The same page in the dark theme](img/record-access-log-entry-dark.png)

## Legal marks

The **Legal marks** tab at `/patients/{ehr_id}/legal-marks` shows the four
marks the law asks the CDR to keep beside the record's content, each read
from FerroEHR's own admin extensions below
`extensions/v1` and each write behind a confirmation.
The tab needs the CDR's admin API (`api.admin`) and, with `[authz.rbac]` on,
the admin role; a register the CDR refuses shows its status in place of its
content.

The patient list leaves out a record under a restriction, and the CDR does not
say whom it is about. An administrator's search for its EHR id opens its
**Legal marks**, and its **Access**, **Access log**, **Care** and **Status** tabs open too, under
*Patient not named* in place of the patient's name, so an
administrator can lift the restriction (GDPR Art. 18(3)).

![A record's Legal marks: the restriction register, the objection to research processing, the compositions held from the person and the retention facts](img/record-legal-marks.png)

[The same page in the dark theme](img/record-legal-marks-dark.png)

- **Restriction of processing** (GDPR Art. 18) lists every request, newest
  first, with its ground, whether a note was recorded, what it covers (the
  whole EHR or one composition), when it was placed and when it was lifted. The
  page does not show the note's text, which can hold what the person said in
  confidence. A lift keeps the request in the register. **Place a restriction** asks for what it covers, the ground (one
  of the four points of Art. 18(1) or a member-state rule) and an optional
  note (`POST /admin/restriction`); **Lift** in an open request's row menu
  ends it (`POST /admin/restriction/lift`).
- **Objection to research processing** (GDPR Art. 21(6)) says whether an
  objection stands, when the person objected and any public-interest
  override. **Record an objection** records it
  (`POST /admin/research-objection`), and the record leaves population
  queries, Extracts and the event stream; reads for care are unaffected.
- **Access delay** (EHDS Art. 3(3)) lists the compositions held from the
  person's own access, with the basis, since when, the end and **Release…**
  (`POST /admin/access-delay/release`); one past its end reads *Ended*. The page
  names and offers the newest 200 compositions, and says so when the record may
  hold more, or when the CDR did not list them. **Hold a composition** asks for the
  composition, the basis the register shows and optionally the last day of
  the hold; the hold ends when that day ends in the site's time zone, and
  without one the CDR's limit (the access-delay register's `max_delay`) decides
  (`POST /admin/access-delay`, which needs `[privacy.access_delay]` on).
- **Retention** shows the jurisdiction and anchor the retention period runs
  from, any EHR-wide hold and how many objects are held from disposal
  (`GET /admin/retention/anchor` and `GET /admin/retention/hold`).

A composition stands in both registers by its name, its day and the start of its
id, so two of one name are told apart. One the page cannot name, as in an
archived record, stands by its whole id, which opens its newest version. The
question before a lift or a release names the composition, its id and what the
register holds of the mark. The registers do not hold who placed a mark.

![Place a restriction: what it covers, the ground and a note](img/record-legal-marks-restrict.png)

[The same dialog in the dark theme](img/record-legal-marks-restrict-dark.png)

![Hold a composition from the person: the composition, the basis and the last day](img/record-legal-marks-hold.png)

[The same dialog in the dark theme](img/record-legal-marks-hold-dark.png)

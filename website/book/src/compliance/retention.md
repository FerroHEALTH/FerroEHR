# Retention, restriction and objection

Three marks sit beside the clinical content, and none of them is an openEHR
concept. The specifications say what a repository must keep and how versions
relate to each other; they say nothing about a period after which data should
go, about limiting the processing of a record that stays, or about a patient
who does not want their data used for research. The law says all three, so
FerroEHR carries them as its own extension and this page is where they are
written down.

Nothing here deletes anything. A record in an openEHR repository is indelible
by design: a deletion commits a new version whose content is removed, and the
history stays, so a retention period in FerroEHR produces a **list**, and
acting on that list is the controller's decision, taken record by record and
carried out through
[physical deletion](../operations-admin-apis.md#physical-deletion).

## The retention register

Two tables and a view in the clinical domain, all driven through the admin API.

`retention_policy` is the register: one row per content category per
jurisdiction, carrying the period, what the period is measured from, and the
legal citation the period rests on.

| Column | Meaning |
|---|---|
| `kind` | The content category: `COMPOSITION`, `EHR_STATUS`, `FOLDER`, or `EHR` for the whole record |
| `category` | Optional: the EHDS category the period is keyed on, named as the [audit category register](../installation/config-audit.md#the-audit-category-register) names it: a priority category by its code (`Patient-Summaries`, `Electronic-Prescriptions`, `Electronic-Dispensations`, `Medical-Imaging`, `Laboratory-Reports`, `Discharge-Reports`) or as `<system>\|<code>`, a declared national category as its `<system>\|<code>`, or `none`; stored as the `<system>\|<code>` token; empty keys the period on every object of the kind |
| `origin` | Optional: the origin the period is keyed on, the id a [`data_origin` grant](#keying-a-period-on-an-origin) in force names; empty keys the period on every origin |
| `jurisdiction` | ISO 3166-1 alpha-2 |
| `period` | How long content of that category is kept |
| `anchor` | What the period is measured from: `last_commit`, `death`, or `majority` |
| `source` | The citation the period comes from, quoted as the act spells it |

`retention_anchor` is the per-EHR half: the jurisdiction whose periods apply,
the anchor instant once the deployment knows it, and any hold that suspends
disposal for the whole record with the reason it was placed.

`retention_due` joins the two and lists what has run out. Each row names the
EHR, the kind, the priority category and the origin where the period is keyed
on one, the citation, when the period expired, and two counts: the objects that are due,
and the objects exempted by a per-object hold.

Ship the register empty and declare the periods your organisation is subject
to. The periods are not the software's to choose: they follow from the law the
deployment runs under, and two of the provisions in the [compliance
overview](index.md) ask for exactly this register: GDPR Art. 30(1)(f) wants the
envisaged time limits for erasure per category of data in the record of
processing activities, and Swiss DSG Art. 25 Abs. 2 lit. d gives the subject a
right to be told the retention period or the criteria that fix it.

### Declaring a period

```http
PUT /ferroehr/rest/extensions/v1/admin/retention/policy
Content-Type: application/json

{
  "kind": "EHR",
  "jurisdiction": "CH",
  "period": "20 years",
  "anchor": "last_commit",
  "source": "EPDV Art. 10 Abs. 1 lit. d"
}
```

**204** on success, replacing any earlier period for that kind, category,
origin and jurisdiction. An unknown kind or category, an unregistered origin,
an unknown anchor rule or a
non-positive period is **400**. `GET /ferroehr/rest/extensions/v1/admin/retention/policy` reads the
whole register back, which is what an access answer and an audit both cite.

### Keying a period on a priority category

EHDS Annex II 3.4 asks the storing components to support retention periods
"that take into account the origins and categories of electronic health data".
Add `"category": "Laboratory-Reports"` to the body above and the period covers only
the objects your [audit category register](../installation/config-audit.md#the-audit-category-register)
map places in that category. The server mirrors the map into the clinical
domain at every boot, so the due list reads the map in force. An object's
category comes from its latest version that carries content: the template id
first, then the root archetype id; every kind other than `COMPOSITION` reads as
`none`. An object the map cannot classify is listed under the longest period
configured for its kind, so a missing map entry can only keep content longer. A
category row with no object is left out of the due list, and a period without a
category lists every object of its kind.

### Keying a period on an origin

Every version records its origins at commit: each `FEEDER_AUDIT`
originating-system id the body carries (RM common, `FEEDER_AUDIT_DETAILS`), or,
for a body that carries none, the origin of the caller that committed it. The
ids a sending system writes are free text, so the origins your deployment
recognises are policy in the CDR: each is the `origin` element of a
`data_origin` grant in force, on the `AGENT` of the system the data come from
([Operational policy](../operational-policy.md#what-the-grants-decide)). An
administrator writes the grant through the Demographic API, and it takes
effect on the next request.

A body without a `FEEDER_AUDIT` committed by the holder of the grant naming
`lab.example`, such as a lab gateway's client, is then stamped `lab.example`;
a direct commit by any other caller keeps this server's `system_id`. Add `"origin": "lab.example"` to a period and it covers only the
objects whose latest version carrying content came from that origin. A period
names only an id a grant in force names, so a misspelt origin is refused with **400**
instead of keying a period that reaches nothing. A period without an origin
lists every object of its kind, and an origin row with no object is left out of
the due list. Ids compare exactly. Origin and category combine: a period keyed
on both lists the objects of that category from that origin.

### Anchoring an EHR and holding it

```http
PUT /ferroehr/rest/extensions/v1/admin/retention/anchor
Content-Type: application/json

{
  "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
  "jurisdiction": "CH",
  "anchored_at": "2026-01-31T00:00:00Z"
}
```

Leave `anchored_at` out until the anchor event is known; nothing is due without
it. Add `hold_at` and `hold_ground` together to suspend disposal for the whole
record: a hold with no stated reason is refused with **400**, because a hold
nobody can account for is not a record of anything.

A hold at object grain is a separate route, and it is the shape Swiss EPDV
Art. 10 Abs. 2 lit. b asks for, where the patient may ask that named data be
exempted from the destruction the same article otherwise requires:

```http
POST /ferroehr/rest/extensions/v1/admin/retention/hold
Content-Type: application/json

{ "vo_id": "df58b2ee-30bd-4b2c-9b7d-3a0f8e5c6d21", "held": true }
```

### Reading what is due

```http
GET /ferroehr/rest/extensions/v1/admin/retention/due?limit=100
```

Oldest first. Every row carries `objects_due` and `objects_held`, so a
controller acting on the list disposes of the first and leaves the second where
they are. An EHR under a whole-record hold does not appear at all.

## Restriction of processing

GDPR Art. 4(3) defines restriction as marking stored data to limit its future
processing, and Art. 18(2) says what is left once the mark is set: storage, and
nothing else without the subject's consent or one of the named exceptions.
FerroEHR implements that literally, at two grains: a whole EHR, or one
versioned object inside it.

A restricted object stays in storage untouched, and every path that would
process it stops:

- a point read, a versioned read and a revision history answer **403**, as do
  the record itself, found by its id or by its subject, its contributions and
  every item tag on what is restricted, with a body naming the restriction, distinct from the authorization **403**, because
  the same caller with the same rights is refused until the restriction is
  lifted;
- AQL results omit it, at every scope, so naming the `ehr_id` does not make the
  content answerable;
- an [EHR Extract](../beyond-core/messaging.md#exporting-an-ehr) omits a
  restricted object, and refuses outright for a restricted EHR;
- the [change-event feed](../beyond-core/outbox-feed.md) neither records nor
  serves an event about it;
- a write to it is refused, an EHR Extract import into it included, and nothing already
  stored changes.

The restriction refusal is the last gate on a write. The checks that need no
transaction run first: a body the template refuses is **422**, and a write to an
EHR whose `is_modifiable` is false, or a second directory for one EHR, is
**409**. Only the commit transaction itself reads the mark and answers **403**.
The order is deliberate. Validation stays outside the transaction so the
transaction is short, and the mark is read inside it so a concurrent lift either
commits before the write and is seen, or waits for it. A malformed write to a
restricted object therefore answers 422 rather than 403: the request is refused
either way and nothing stored changes, but the status names the gate that
stopped the write, not whether the restriction is in force.
`GET /ferroehr/rest/extensions/v1/admin/restriction?ehr_id=…` answers that.

```http
POST /ferroehr/rest/extensions/v1/admin/restriction
Content-Type: application/json

{
  "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
  "vo_id": "df58b2ee-30bd-4b2c-9b7d-3a0f8e5c6d21",
  "ground": "gdpr-18-1-a",
  "note": "accuracy contested on 2026-09-15"
}
```

Omit `vo_id` to restrict the whole record. `ground` is one of the four
Art. 18(1) points (`gdpr-18-1-a` through `gdpr-18-1-d`) or `national` for a
member-state rule that goes beyond them, which is how German BDSG § 35 Abs. 2
and Abs. 3 are carried.

`POST /ferroehr/rest/extensions/v1/admin/restriction/lift` with the same grain lifts it. The register
keeps the request and stamps it lifted rather than removing it, because
Art. 18(3) makes the sequence itself the obligation: the subject is informed
**before** the restriction is lifted, and a register that forgot the request
could not show that anyone was. `GET /ferroehr/rest/extensions/v1/admin/restriction?ehr_id=…` reads
the whole sequence back. Lifting a whole-record restriction leaves an
object-scoped one standing on its own.

## Objection to research processing

GDPR Art. 21(6) gives the subject a right to object to processing for
scientific or historical research or statistical purposes under Art. 89(1),
unless the processing is necessary for a task carried out for reasons of public
interest. That is narrower than Art. 18: it reaches research, not care.

While an objection stands, the EHR is absent from every full-population AQL
query, from every export, and from the change-event stream, the three surfaces
a secondary-use consumer reads this repository through. A query that names the
`ehr_id` and a read of the record by the treating clinician are untouched.

```http
POST /ferroehr/rest/extensions/v1/admin/research-objection
Content-Type: application/json

{ "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398", "objected": true }
```

Send `"ground": "…"` beside `"objected": true` to record the public-interest
ground the article admits for an override: the EHR returns to the research
population and the ground says on whose authority. Send `"objected": false` to
withdraw the objection entirely; a withdrawal carries no ground, because there
is nothing left to override.

## The audit trail, and the access-log ceiling

Setting and lifting any of these marks is an access record of its own, naming
the EHR, the object where the act was object-scoped, and which register moved.
These are the acts a supervisory authority asks about after the fact, so they
are in the trail beside the reads and writes.

The trail has a retention question of its own, and it runs the other way:
the law sets a **floor** below which an access log may not be reaped (three
years from each date of access in every EU Member State under EHDS Art. 9(2),
five years in the Netherlands, one year in Switzerland), and a national rule
can set a **ceiling**. SGB V § 309 Abs. 1 asks the controllers of a German
telematics-infrastructure application to keep access logs for the three-year
limitation period, and Abs. 3 requires deletion without delay once it has run.
Which of these binds a deployment is the controller's to know, so the
controller declares the period and each bound in its access policy
(`ACCESS_POLICY.log_retention`). FerroEHR ships no table of national law; the
one provision it names itself is EHDS Art. 9(2), for a controller that
declares itself in the Union. A German § 307 controller writes:

```json
"log_retention": {
  "_type": "ACCESS_LOG_RETENTION",
  "name": { "_type": "DV_TEXT", "value": "Access log retention" },
  "archetype_node_id": "id18",
  "in_union": true,
  "period": { "_type": "DV_DURATION", "value": "P3Y" },
  "ceilings": [{
    "_type": "ACCESS_RETENTION_BOUND",
    "period": { "_type": "DV_DURATION", "value": "P3Y" },
    "ground": { "_type": "DV_CODED_TEXT", "value": "SGB V § 309 Abs. 1",
      "defining_code": { "_type": "CODE_PHRASE",
        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "https://www.gesetze-im-internet.de/sgb_5/" },
        "code_string": "__309.abs_1" } }
  }]
}
```

The server refuses the policy write when the period breaks a bound it
declares, including no `period` (keep forever) under a ceiling, and when a
ceiling sits below a floor, rather than silently preferring one. Germany is a
Member State, so the Art. 9(2) floor of three years applies as well. Both
rules are three calendar years, which is why the period above is stated in
years: `P3Y` meets the floor and the ceiling exactly. A day count cannot:
three calendar years span 1095 or 1096 days, so a floor in days has to be
1096 and a ceiling 1095.
An openEHR access-log entry carries its own end: it states `retain_until`
and the grounds of its period when it is written, and once that day has passed
the server replaces it by a tombstone that keeps its window's seal whole. The
registers on this page never shorten or lengthen that period, and none of them
removes an entry. An erasure a law orders before the end takes the same
tombstone path through an administrator operation that is itself recorded.
A tombstone is kept as long again as its entry was and then folds, with the
tombstones around it that are past their end too, into one recorded gap of
the chain, so the log stops growing at the retention horizon. An entry
imported with an EHR from another system ends the same way at the
`retain_until` it states, and its tombstones fold once no imported record
still kept needs them to verify.
Retention of the trail itself is described in
[Audit](../ehds-logging.md#retention-and-who-chooses-it).

## What this page does not claim

The registers record decisions and make them checkable. They do not make a
deployment compliant with any of the provisions named above: the periods, the
grounds, the notifications, the weighing of an objection and the decision to
dispose of a record are all the controller's, and the [shared responsibility
page](shared-responsibility.md) says which side of the line each one falls on.

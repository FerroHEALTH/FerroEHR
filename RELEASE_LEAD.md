# 6.0.0-rc18

6.0.0-rc18 replaces 6.0.0-rc17. It repairs who can change and read the access settings of a record, so everyone who runs a candidate should move to it. It is a test build and no production release. New since 6.0.0-rc17:

- **For who builds on the API: AQL compares by what a value is.** Numbers compare as numbers and dates as moments, and no part of a query is passed over in silence. Some queries answer other rows than before (#8488, #8489, #8492).
- **For who builds on the API: fewer addresses of our own.** 78 of our 133 extension operations are gone, because AQL, ITS-REST or a command of the server does the same (#8418).
- **For who builds on the API: a stored write is answered as stored.** A client no longer gets an error for a document that is in the record, and does not store it twice (#8480).
- **For patients and privacy officers: a query over persons says whose data it read,** and a person without a record reads their own access log (#8429, #8430).
- **For doctors and nurses: a document from another system shows its correction,** a draft is marked in every list, and a problem that came back stands among the open ones (#8318, #8400, #8398).
- **For operators: HL7 v2 reaches FerroBRIDGE on Kubernetes,** by one setting of the Helm chart (#8475).
- **For operators: a merge that was undone stays undone,** in whatever order the messages of the patient index arrive (#8392).

### What your application notices

**Some AQL queries give other rows.** The [table of these queries](https://github.com/FerroHEALTH/FerroEHR/blob/v6.0.0-rc18/changelog.d/8488-date-in-an-element-by-its-instant.fixed.md) has, for each, the answer before, the answer now and another way to ask it. Look at your stored queries for these:

- **A value of an `ELEMENT`** compared as text: 10 was not more than 9, and 10:00 in Amsterdam came after 09:00 UTC. Numbers and moments compare as such now, also in `ORDER BY`, `MIN` and `MAX`, and `MAX` answers a number where it answered a text (#8489, #8490).
- **A list inside one entry answers a row for each element,** where it answered one cell with an array: participations, links, identifiers, term mappings. Two conditions on one list hold for one element together. `NOT (path = 'x')` is true when some element differs; for "none is x" write `NOT EXISTS` ([how to ask it](https://ferroehr.eu/docs/dev/querying-aql.html), #8439).
- **A whole text beside a string** is unknown: `c/name != 'Report'` keeps no row. Write `c/name/value != 'Report'` (#8495).
- **A predicate that was passed over** is a `400` that names it, such as one on an `EHR` or `VERSION` variable in a path. Compare the same path in `WHERE` (#8492).
- **The latest version is the one added last.** A document received from another system and corrected here is answered with its correction, and its version id can read `…::2.1.1`. `If-Match` and a `DELETE` name that one (#8318).

**`Accept` is judged before a write.** A write that answers with a body is refused with `406` when it cannot answer in what `Accept` names, and nothing is stored, also when you ask for no body. What is stored is answered with `201` or `204`, its `ETag` and its `Location`, and without a body when the body cannot be given (#8480).

**What a CONTRIBUTION refuses now:**

| It holds | The answer |
|---|---|
| A deletion of the `EHR_ACCESS` | `409`, to everybody (#8521) |
| An attestation of the `EHR_ACCESS` by somebody who may not write it | `403` (#8523) |
| An `EHR_STATUS` that names another subject, or a first one, while the record holds exclusions or a marking | `403`, but for the administrator (#8524) |
| A change to a care relationship the caller may not read | `400` (#8418) |
| A later version of a care relationship for another patient, or under another name | `422` (#8418) |
| An access role or a system agent with two names | `422` (#8407) |

It accepts one thing more: a draft that lacks a required value can be given up (#8481).

**FLAT and STRUCTURED refuse what they cannot keep,** where they passed over it or filled something in: an unknown `ctx/` key, a limit without its number, a code without its terminology, a multimedia value without its size or type (`422`), and one place given twice (`400`). The answer names the key and never the value (#8201, #8413, #8467).

**Addresses that are gone.** They answer `404`, or `405` where another method stays. All are below `/ferroehr/rest/extensions/v1`. ITS-REST loses nothing.

| Gone | Use instead |
|---|---|
| `/care_relationship`, `/versioned_care_relationship` | AQL over `PARTY_RELATIONSHIP`, and `POST /demographic/contribution` to write |
| `/demographic/party-list`, `/admin/patient-list` | AQL over `PARTY`, `PERSON` and `EHR` |
| `/ehr/{ehr_id}/access_log` | AQL over `ACCESS_LOG_ENTRY` |
| `/ehr/{ehr_id}/contribution` (the list), the history of a directory, versions of the access settings | AQL over `VERSION v[ALL_VERSIONS]` |
| `/demographic/party/{id}/reverse_relationships` | AQL over `relationships/target` |
| `/terminology` | your FHIR terminology server itself |
| `/admin/config` | `GET /management/env`, which you switch on |
| Dump, load, integrity, archive, audit delivery, deletion of a party, a template or a query, undone merges, sealing and erasing the access log | a command of `ferroehr`, such as `ferroehr dump` |

The query or the command for each address stands in the `removed` files of [changelog.d](https://github.com/FerroHEALTH/FerroEHR/tree/v6.0.0-rc18/changelog.d) that begin with `8418`. With SMART, a client that moves to AQL needs a scope for queries, such as `user/aql-*.s`.

**Less for who may not read or change it.** The [advisory](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-3wrg-mwff-8x6m) has the whole list:

- An imported EHR Extract that changes the access settings of a record answers `403` to who may not write them (#8522). Exclusions that were ended are shown to the administrator alone (#8526).
- A COMPOSITION address answers `404` for the id of anything else (#8525).
- `GET /ehr?subject_id=` answers `404` when the caller may not read the `EHR_STATUS` (#8528), and AQL leaves the subject of such a record out (#8529).
- The person sees in their access log that somebody was refused, and no longer why (#8527).
- A cohort query that does not say which records it counts is withheld as a small group when you set `small_cell_threshold`. Select `e/ehr_id/value` too (#8530).

### Before you upgrade

- **Make a backup and pick a quiet moment.** The first start, or `ferroehr db migrate`, runs eleven migrations. Three build an index, during which commits wait: one over the versions of each store, and one over the texts of parties. Reads go on. We expect a few seconds for each million versions and did not measure it ([Upgrades](https://ferroehr.eu/docs/dev/upgrades.html)).
- **Remove `terminology` from `[api]`** (`FERROEHR__API__TERMINOLOGY`). The server does not start on it (#8418).
- **With `deployment.profile = "production"` and a patient index:** the server does not start when `record.subject_index` is `"pixm"` and there is no `[pix]` table. Add `[pix]`, or add `merges_not_followed` to `deployment.accepts` (#8333).
- **Give the viewer your terminology server** in `[terminology.endpoint] url`, or its forms offer the general care role alone (#8418).
- **If a proxy passes the host on in `X-Forwarded-Host`,** let it set `Host`. The viewer reads `X-Forwarded-For` and `X-Forwarded-Proto` and no other (#8445).
- **With the Helm chart and FerroBRIDGE:** the render refuses `bridge.config.hl7v2.enabled`, `listen`, `tls` and `plain`. Use `bridge.hl7v2`, name who may reach the port in `bridge.hl7v2.ingressFrom`, and turn on TLS there (#8475). FerroBRIDGE has a new key for patient numbers: back up the Secret the chart makes, or make your own first when you name your own Secrets (#8465).
- **If you run FerroPIX,** upgrade in this order: FerroEHR, FerroTERM 0.8.6, FerroBRIDGE 0.0.44, FerroPIX 0.0.74. Stop the old FerroPIX before the new one starts, back up its database, and run `ferropix matching unconfirmed` after it (#8465).
- **In a rolling upgrade,** load no archive through an old replica, and restart one new replica when the last old one has stopped (#8463, #8318).

### After the upgrade: check the access settings

**Do this if you use exclusions, a marking or gate-keepers.** Earlier candidates let some people with rights in the system change these settings who should not have been able to. We know of nobody who did. The [advisory](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-3wrg-mwff-8x6m) says what was possible and what to look at. Start with this, as the administrator of the database:

```sql
SELECT ehr_id, vo_id, trunk_version, committed_at FROM clinical.version
WHERE kind = 'EHR_ACCESS' AND lifecycle_state = '523';
```

A row is a record whose access settings were deleted once. Read the version before it and commit its settings again.

If you have access rules on an archetype and loaded an archive with an earlier candidate, those rules passed over the loaded records. The first start repairs that. Check what was read of those records until then (#8463).

### Wrong in 6.0.0-rc17, and right now

- **The access log did not say whose data a query over persons read,** in every release since 5.1.0. It does now. For earlier queries it cannot be found out afterwards. A `SELECT DISTINCT` names whom it served when it selects `e/ehr_id/value`, and any other says in the log that it does not (#8429, #8430).
- A write that was refused at the last moment could stop the sealing and the delivery of an audit log. After the upgrade the server clears what was left by itself (#8418).
- `SELECT DISTINCT` with `ORDER BY` and `LIMIT` could answer the wrong rows (#8491).
- The viewer showed a problem that came back as ended, and a draft as a finished document (#8398, #8400).
- An import did not say which documents no template had checked. It does now (#8335).

### Known gaps

- Two contributions at the same moment can each make a root folder of the same record, and a contribution can change the template of a document, which `PUT` refuses (#8497, #8498).
- A value without an offset is read in the time zone of the database server. Run it on UTC, because in a named zone a time without an offset can miss an equal one that has it (#8508).
- `POST` and `PUT` refuse a draft that lacks a required value. A CONTRIBUTION takes it (#8482).
- A reader of the change feed can miss a commit when an objection is overridden and lifted while it reads (#8517).
- A patient can still have two records after a merge. A lookup tells you of the other one, and the viewer does not (#8331).

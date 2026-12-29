# 6.0.0-rc19

6.0.0-rc19 replaces 6.0.0-rc18. It repairs five faults in who may read and change a patient's data, so everyone who runs a candidate should move to it. It is a test build and no production release. We found all five in our own review and know of no use of any of them.

| Is this about you? | What was wrong | Notice |
|---|---|---|
| Somebody who is no administrator may import EHR Extracts | An import could bring in logins and roles that only an administrator may make, and wrote into a restricted or closed record | [high](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-6c8h-xqx9-7344) |
| You have access rules by template, archetype, category, origin, episode or time | They passed over imported documents, earlier versions and deleted ones | [high](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-4jfr-xcw5-q2j3) |
| You give an app or a device fewer rights by its scopes, such as "may only create" | It could change and delete through a CONTRIBUTION or an extract, and read the persons a document names | [high](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-r3xq-8m7q-7mfp) |
| You run the patient identity feed (`[pix]`) | One patient's number could open another patient's record | [medium](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-6cpf-vf98-w2xp) |
| Patients, representatives or apps for one patient sign in | They could read the names and numbers of the persons in the store, learn who has a record here, and replace a query all users share | [medium](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-m242-78qh-g42r) |

Each notice says who could do what, how to see whether it was used, and what to do if you cannot upgrade.

**If you have the admin API on** (`[api] admin`, off unless you set it): `DELETE …/admin/ehr/all` with an empty list of ids deleted every EHR in the store, in every release since 3.0.1. It answers `400` now and deletes nothing. Until you have upgraded, turn the admin API off or refuse that path at your proxy. A request without the parameter still deletes everything, as the openEHR specification has it, so let your client check that its list holds an id (#8182).

Also new since 6.0.0-rc18:

- **For operators: an installation for real data.** `docker-compose.production.yml` and the Helm chart run on four database logins, so the server cannot change its own tables, and the login that serves the records cannot read who the persons are, nor the other way round (#8373).
- **For operators: after a restore, what was withdrawn is withdrawn again.** `ferroehr recovery replay` shows what was erased or lifted after the backup and does it once more when you say so. An opt-out and a restriction are written again by hand (#8361).
- **For who builds on the API: AQL answers more forms.** `VERSION` stands under `OR` and `NOT CONTAINS`, and a predicate finds what the same condition in `WHERE` finds (#8499).
- **For who builds on the API: a draft may lack values** by `POST` and `PUT` too, and a record moves to a new version of its template (#8482, #8498).
- **For doctors and nurses: what the sender wrote is kept.** The word beside a kind of change or a state is served as it was sent, in the sender's language (#8316).

### Before you upgrade

Do these in this order, some days ahead where you can. The first three are about access and are easily missed.

1. **Give the scopes that are now asked for,** in your authorization server, or these clients get `403` from the first minute (#8596, #8597):

   | Who | Needs beside what it has |
   |---|---|
   | A client that changes or deletes through a CONTRIBUTION or an import into an existing record | `u` to change, `d` to delete, on `composition-*` or on the template |
   | A patient who sets who may see their record | `patient/composition-*.u` |
   | FerroBRIDGE, where it moves documents after a merge that was undone | `system/composition-*.u` |
   | FerroBRIDGE with `[facade.consent]` | `composition-*.cru` in the token of the person who asks |
   | A client that moves whole records with their persons | the `access_demographic` grant |
   | A script that loads its ADL 1.4 archetypes again | `template-*.cu` |

2. **Look at what came in by an import.** Run the statements of the notices on [imports](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-6c8h-xqx9-7344) and on [access rules](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-4jfr-xcw5-q2j3), and keep the answers. The first list of the second notice is empty after the upgrade.
3. **With `[pix]`, look for two patients on one `PERSON`.** The [notice](https://github.com/FerroHEALTH/FerroEHR/security/advisories/GHSA-6cpf-vf98-w2xp) has a statement that only reads. From the upgrade on such a `PERSON` is found by no number, **the right one too**, until you have put it right. Tell those who find these patients by a number how they reach the record meanwhile. Check too that FerroEHR's client may search patients at the index (`system/Patient.rs`), or the messages of the index wait (#8600).
4. **If you import into existing records,** read in [Upgrades](https://ferroehr.eu/docs/dev/upgrades.html) what is refused now, and the way out of each. Your settings and rules hold for an import as for any other change (#8599).
5. **Remove `legal_purposes` from `[authz.party_binding.patient]`.** The server does not start on it (#8421). `ferroehr config check` of the new image finds it.
6. **With the Helm chart: plan the move to four database logins,** unless you run on `values-production.yaml` already. A values file with one Secret is refused. [The page](https://ferroehr.eu/docs/dev/installation/kubernetes.html#move-a-store-that-ran-on-one-login) has the steps; try them on a copy of your database first, and do not run them while the old server still serves (#8373).
7. **With FerroBRIDGE:** give it the right to change and to delete (#8568), and move it to 0.0.48 together with FerroEHR (#8682).
   Read "The upgrade, in one order" on [its release page](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.48) too. Three things there have to be done while the old one still runs. Up to 0.0.47 it answers `503` on FHIR `Patient` beside this release, where `annex-x` is in `[mappings] shipped` and `[cdr] demographic = true` is set. 0.0.48 does not (#8658).

### While you upgrade

Pick a quiet moment, and count on a time without the server.

1. **Stop FerroBRIDGE if you run it:** scale it to 0 and wait until it is gone. Check first that your HL7 v2 senders keep their messages and send them again.
2. **Make a backup, let it end, and try it.** A `pg_dump` that still runs holds up the migrations, and commits wait behind it.
3. **Stop every server, and start only new ones.** With the Helm chart, make the four logins between the two. One of 6.0.0-rc18 with signing on cannot read a version whose sender used words of their own (#8316).
4. **Wait until `/health/readiness` answers `200`.** The first start, or `ferroehr db migrate`, runs 8 migrations, and the start then writes the missing template names of imported documents before it serves a request. `/health/liveness` answers meanwhile (#8593). We did not measure how long it takes on a large store.
5. **Start FerroBRIDGE again if you stopped it,** and see that the messages your senders kept come in.

To go back, restore the backup. We did not try 6.0.0-rc18 on a store that 6.0.0-rc19 has started on.

### After the upgrade

1. **Try one client of each kind** from the table above, and one login a rule should refuse.
2. **If an old replica ran beside the new ones after all,** restart one new replica when the last old one has stopped, so documents it imported are filled in too (#8590).
3. **With `[pix]`, run the statement again** and take the steps of the notice for each row. `pmir_refused_messages` reads `DEGRADED` until you have: that is expected (#8600).
4. **Delete what an import should not have brought.** The upgrade takes no login, role or right away that is there already (#8598).
5. **If a reader of the change feed read a record while a mark stood on it that is lifted by now,** let it read that record once more (#8432).

### What your application notices

**Other answers for who may not see it:**

| Request | The answer now |
|---|---|
| A CONTRIBUTION with one change the token has no scope for | `403` for the whole set, and nothing is stored (#8596) |
| An import with a person, role or team its caller could not write alone | `403` for the whole import. This holds for nearly every record written by professionals who log in, since the composer names them (#8598) |
| An import into a restricted record; into a closed one | `403`, for an administrator too; `409` (#8599) |
| An export that names persons the caller may not read | an item that says one was left out, in place of the person (#8597, #8598) |
| `POST /message/export` with a `subject_id` the caller may not find | `404`, as for an unknown one (#8595) |
| A cohort query, or a template or stored query sent by a patient or a representative | `403` (#8595) |
| A query by a patient, a representative or an app for one patient that names no EHR; one whose `ehr_id` is no EHR id, or that asks for persons | `403`; `400` (#8620) |
| A folder that names an object that is not here, for a caller who may read some objects alone | the reference is left out (#8592) |

**Rules follow each version.** An earlier version is served when both it and the latest one are allowed, and a revision history leaves out what the caller may not read (#8591). A rule you make stricter also decides the requests that are under way (#8594).

**A version is judged by itself too when something is done to it.** An attestation, a change or a deletion in a CONTRIBUTION that names a version its caller may not read is refused as one of a version that is not there, and nothing of the set is stored (#8620).

**Compare codes and not words.** `change_type/value` and `lifecycle_state/value` hold what the sender wrote. `= 'creation'` misses an "aanmaak", and `!= 'deleted'` lets a "verwijderd" through. Compare `defining_code/code_string`: `249` is a creation, `523` a deletion. Look at your stored queries (#8316).

**An error you may have relied on is gone.** These are stored now, so check for them yourself:

- an update that names another template than the version before it, which was `422` (#8498);
- a second folder hierarchy of the same name in a CONTRIBUTION, which was `409` (#8497);
- a folder reference to an object that is not in the record, which was `422` (#8497).

**Some AQL queries give other rows:**

- What a folder refers to is read at its latest version when a `VERSION` stands over the folder. For every version write `FOLDER f CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c` (#8543).
- Two conditions in one predicate hold for one item of a list together (#8499).
- Classes that `AND` joins below a `VERSION` come from one version (#8540).
- `e/system_id/value` is the system the EHR was created in (#8536).

**Two addresses are gone:** `GET …/admin/access-log` and `GET …/ehr/{ehr_id}/subject`. AQL answers both (#8419, #8421).

**XML with an unknown attribute** is a `400` that names it. It was dropped without a word (#8190).

### Known gaps

- **5.x gets no repair.** The [end of the 5.x line](https://github.com/FerroHEALTH/FerroEHR/blob/v6.0.0-rc19/SECURITY.md#supported-versions) was announced with 6.0.0-rc18. The first, second, third and fifth notice say what you can do on 5.x until 6.0.0 is out. We read those steps in the code and tried none on a running 5.x. The feed does not exist there.
- With `[pix]`, a search the patient index refuses for good holds up every message behind it, and no health indicator shows it. The log does.
- A policy you make stricter while an import runs, or while a CONTRIBUTION with more than compositions is checked, does not decide that one (#8602).
- An imported folder can lack a reference its client does not see. The object stays (#8603).
- With `record.subject_index = "local"`, a record filed under a patient's own number is found by that number even after the index gave it to somebody else.
- `ferroehr recovery replay` does not write an opt-out or a restriction again: it lists them for you (#8361).
- **Stop every server before you restore a database.** One that keeps running decides by what it read before (#8571).

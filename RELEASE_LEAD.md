# 6.0.0-rc22

6.0.0-rc22 replaces 6.0.0-rc21. It is a test build and no production release. Everyone who runs a candidate should move to it; rc21 gets no repair.

**To know before you start:**

1. **If FerroEHR receives messages from a patient index such as FerroPIX, and patients sign in here, this candidate does not work for you yet.** It refuses each message that changes the `PERSON` of such a patient, and the other patients in that message are not updated either. It was seen on rc21, and the code is the same here, so moving from rc21 makes it no worse. There is no way around it yet: see "Known gaps" below (#8867).
2. **If a connection pooler stands between FerroEHR and PostgreSQL, set it to session mode before you upgrade** (PgBouncer: `pool_mode = session`), or connect to PostgreSQL directly. FerroEHR needs connections that keep their session settings, and the new server and `ferroehr db migrate` refuse any other with exit status `78` before they change anything. See [What a connection pooler must keep](https://ferroehr.eu/docs/dev/installation/several-instances.html#what-a-connection-pooler-must-keep) (#5589).
3. **Stop every server of rc21 before the first new one starts, and copy the journal of withdrawals with the backup** if you keep one. No server of rc21 starts again on an upgraded database: the way back is the backup.
4. **A system that writes what professionals did names their issuers.** Its `relay` grant needs a list. Without one this candidate goes on and warns; 6.0.0 refuses each such act (#8589).
   **Do patients or their representatives write through that system, such as through the FHIR facade of FerroBRIDGE 0.0.50 or 0.0.51?** Then put the issuer of their tokens in the list too. A list without it refuses what they write with `422`, and a grant with the origin `person` does not change that for these releases (#8822).
5. **An erasure waits for a restriction.** Where a restriction of processing is in force, the erasure of an EHR answers `409` and removes nothing (#8711).
6. **If you allow `create_at_login`, look at your grants first.** The steps are on the page [Upgrades](https://ferroehr.eu/docs/dev/upgrades.html).
7. **With FerroBRIDGE and FerroPIX from the chart,** FerroBRIDGE needs `system/Patient.rs` in FerroPIX, and FerroPIX needs a data steward, also at night.
8. **A dump of rc21 or earlier is refused by `ferroehr load`,** because it does not say which records were restricted. Upgrade the source to rc22 and dump it again, or load it with `--marks-unknown` and set the marks again (#8828).

What is new since 6.0.0-rc21:

- **For operators: what was erased stays erased after a restore,** with a journal of withdrawals: a record made and erased after the backup, a document that was moved before its erasure, and a patient of the identity feed (#8721, #8711, #8696).
- **For operators: a restore with a changed and then restricted record ends.** Before, the server did not start (#8824).
- **For operators: a journal on a volume that hangs is noticed** within five seconds, and the health page says how many acts wait (#8660).
- **For patients: a hold on a result ends, and a restriction is lifted, also while the journal cannot be written.** Both were answered `503` (#8664).
- **For doctors and nurses: the summary shows medication and vital signs of older archetype versions.** They were missing (#8796).
- **For who builds on the API: a document that names a missing image is told** instead of stored without a word (#8712), and an import says when a directory lost references (#8603).
- **For operators: a dump keeps the restriction, the hold and the objection of a record.** Before, the loaded record was open (#8828).
- **For patients: what they or their representative write through another system is stored as theirs,** when that system has a grant with the origin `person`. Under that grant it replaces nothing a professional inserted; a system that also has `relay` or `device` can still delete any document (#8822).
- **For doctors and nurses: the lists of the viewer say that the patient or a representative wrote a document** (#8834).
- **For doctors and nurses: a document opens also when one of its images is lost** (#8826).
- **For doctors and nurses: the viewer shows the images of a document,** and says when one is missing (#8817).
- **For who builds on the API: a request during which the access settings of its EHR change is answered `503`,** when it names an image, or reads or writes a directory. Before, it could answer `422`, or lose a reference of the directory (#8838).

### Before you upgrade

1. **Is there a pooler between FerroEHR and PostgreSQL, such as PgBouncer or the pooled address of a managed database?** Set it to session mode, or put the direct address in every `url`, `migrate_url` and `listen_url`. Give it at least `[database] connection_budget` server connections (40 by default) for each instance. Then run `ferroehr db verify` of the new image with the configuration of the server, before `ferroehr db migrate`, which checks only the addresses it prepares the schema on. It tries every `url` and `migrate_url` and writes nothing: exit status `78` names the one to change, and a word about a missing migration means that they are right (#5589).
2. **Run `ferroehr config check` of the new image** on your configuration.
3. **Give a system that also sends what names no clinician a second grant with the origin `device`,** while rc21 still runs. That is so for FerroBRIDGE with `device_identifier_issuer`. Then ask with the two queries of [Upgrades](https://ferroehr.eu/docs/dev/upgrades.html) which issuers it named so far (#8589).
4. **Write down which EHRs are under a restriction,** if you have erasures to do: lift one before the erasure, with the person who asked for it (#8711).
5. **If you moved documents after an undone merge and then erased the last record,** know that the upgrade empties what was left of them in the first one. Only the backup brings it back (#8711).
6. **Take [the order of the book](https://ferroehr.eu/docs/dev/upgrades.html#upgrade-ferropix-and-ferrobridge-in-order) for FerroBRIDGE 0.0.50 and FerroPIX 0.0.79.** The book lists what to give each of them before. Stop FerroEHR too before the backup of its step 2.
7. **Save FerroSMART's database** if you run its overlay: 0.27.1 does not start on the database of 0.28.0 (#8848).
8. **If you use `[pix]`, name FerroEHR's client in `subscriber_client_ids`** of its pseudonym domain in FerroPIX (from 0.0.72 on, empty by default). Without it the feed carries no pseudonym, so a patient who has no `PERSON` in FerroEHR gets none, and a merge or a split of such a patient moves nothing; a `PERSON` that carries the patient's hospital number is still followed. You see it in FerroPIX's console, on the page of the pseudonym domain: "Told in the feed" says "None". **Set it there,** or with `PATCH /operator/pseudonym-domains/{id}`. That takes all three lists and a reason, and each list replaces the one before, so name the clients that are in them again. In FerroPIX's configuration file it works only for a domain FerroPIX does not have yet; on one that runs already, the file changes nothing. FerroPIX then sends the pseudonyms that exist once, and FerroEHR makes the missing `PERSON`s. A subscription made before FerroPIX 0.0.72 has to be enabled again. This point was read in the code of FerroPIX 0.0.79 and not run.

### While you upgrade

1. **Stop every server of rc21.** `helm upgrade` alone does not: it replaces them one by one. So scale the Deployment of FerroEHR to 0 first, and wait until its pods are gone. A server of rc21 that runs goes on beside the migrated database, but it does not start again there: it ends with `migration 49 was previously applied but is missing`. With a journal of withdrawals the stop is needed in any case: an old server beside a new one can leave the content of an erased record in the journal until `keep_days` has passed.
2. **Then make a backup of each database, and let it end.** With `[recovery]`, copy the journal directory now too. Try in the days before whether you can restore such a backup.
3. **Start the new servers,** and scale the Deployment back if Helm did not. **Wait until `/health/readiness` answers `200`.** In our test the four migrations took less than a tenth of a second, but for one: it grows with the patients the identity feed names without a person in FerroEHR, and took 8.5 seconds for two million of them, on PostgreSQL 19 (run 52964051369).

**From 6.0.0-rc16 to rc20,** do also what the pages of the candidates in between ask. The database of each of rc16 to rc21 moves to this one directly; the steps for your configuration and your clients add up. The page of [6.0.0-rc21](https://github.com/FerroHEALTH/FerroEHR/releases/tag/v6.0.0-rc21) has the most of them: the scope to read for a client that queries, and the longer first start on a large store.

**To go back,** restore the backup together with the copy of the journal. Keep the newer journal: it alone says what was withdrawn after the upgrade. Do each of these acts again by hand before you let anybody in.

### After the upgrade

1. **Add the list of issuers to each `relay` grant.** The log of the start and the health indicator `relay_grants` name those without one (#8589).
2. **If you allow `create_at_login`, run `ferroehr party-binding check`** and follow the step on the page Upgrades.
3. **With images in an object store,** run `ferroehr db sweep-blobs --apply` once (#8711).
4. **Look for documents of patients that a relay stored as a professional's,** with the queries of the page Upgrades. Put your client's name for `lab-relay`. They miss an identifier without a type, and a document that also names a clinician is right as it is. If there are any others, give that system a grant with the origin `person` and run a release of it that writes them as the patient or a representative. Until then this candidate stores them as before, where the list has their issuer or there is none, and answers `ferroehr-notices: person-named-as-professional=1`; 6.0.0 refuses them with `422` (#8822).

### What your application notices

| It does | The answer |
|---|---|
| Erases an EHR while a restriction of processing is in force in it, or on a document that was moved into it | `409`, nothing is removed (#8711) |
| Writes a `relay` grant without `professional_identifier_issuer` | `422` (#8589) |
| Writes, under a grant with the list, a composition whose composer and performers have no identifier of a listed issuer | `422`, and the text says why (#8589) |
| Signs a professional in for the first time without a `fhirUser`, under a `create_at_login` grant with `admit_assurance` alone, or with a `fhirUser` that names a `Person` | `403`, `refused-unbound` (#8831) |
| Writes a document that names an image this server does not hold | `422`: send the image as `data` without `uri` (#8712) |
| Asks for an erasure, a restriction, a hold or an opt-out while the journal of withdrawals does not answer | `503`, and it is not in force (#8660) |
| Writes a document that names an image, reads or writes a directory, or queries for a `FOLDER`, while the access settings of that EHR change | `503` with `Retry-After`, and nothing is stored: send it again (#8838) |
| Writes, through a system, a composition composed by a `PARTY_SELF` or a `PARTY_RELATED` without a grant of the origin `person`, unless a `relay` grant fits and a performer is a professional | `403`, and the text names the origin (#8822) |
| Names, through a system, somebody else than the EHR's subject in the `external_ref` of a `PARTY_SELF` composer, or anybody in an EHR without a subject | `422`: leave the reference out (#8822) |

An import can answer `ferroehr-notices: references-dropped`, `references-not-judged` or `image-missing`. The change feed can carry the erasure of one document, with `"ehr_id": null` and its `vo_id`.

### Known gaps

- **A patient who can sign in here stops messages of the patient index** (#8867, in every candidate since rc1, seen in a run on rc21). If FerroEHR receives messages from a patient index and a patient can sign in here, FerroEHR refuses each message that changes this patient's `PERSON`. The whole message is refused, so the other patients in it are not updated either. `ferroehr pmir list --operator <name>` shows it with the reason `commit`; other faults have that reason too, and the server's log then says that the `PERSON` "is protected by the party binding". There is no way around it yet. Do not take the sign-in off the `PERSON` for it.
- **Retrying an old message of the patient index can put back a pseudonym that no longer holds** (#8865, by reading, not run). It takes an operator's `ferroehr pmir retry`; nothing does it by itself. The older message is then applied as if it were still true, and the patient's number opens the record under the old pseudonym. FerroEHR refuses such a retry only when a later message about the patient was applied, and not even then when the older one was refused as `unanswered`. So before a retry look in the party database, because `ferroehr pmir list` shows refused messages alone: `SELECT message_id, state, received_at, identities FROM party.pmir_message WHERE identities && (SELECT identities FROM party.pmir_message WHERE message_id = '<older id>') ORDER BY sequence`. If a later row names one of the patients, do not retry the older message. Have the patient index announce every patient of the older message again; do not rely on `ferroehr pmir read-back` here, because in this release it can skip such a patient without saying so. Settle the older message with `--decision discard` only when the same query shows, for each of its patients, the new announcement (received after you asked for it, its id not starting with `read-back-`) as `applied`. If it is `refused` or missing, settle nothing: the older message can be the last trace of what was said about the patient. This goes before "the oldest first" in step 4 of the page on `[pix]`.
- **Searches over all patients can slow down on a busy connection** (#8870, measured on this candidate's code, 53037480689 and 53042513408). Once one database connection has run the same search (by template, by archetype, by the kind of entry) about eight times, PostgreSQL can keep a worse plan for it: on a store of 540 compositions it then reads 4 to 14 times as much, and on one of about 60,000 a search by archetype went from about 6 to 93 ms (PostgreSQL 18). The plan does not change what the search finds. There is no setting we have measured as a way around it.
- **5.x gets no repair.** [The 5.x line has ended](https://github.com/FerroHEALTH/FerroEHR/blob/v6.0.0-rc22/SECURITY.md#supported-versions).
- **Two patients who were one in FerroPIX for a while (#8840):** use *Undo latest merge* there, and not *Take out*. With FerroPIX 0.0.79, *Take out* leaves the pseudonym with the first patient, so what was stored under it in that time opens at the first patient, also when it is of the second. Look at such a record by hand (read in the code, not run). Do not run a FerroPIX later than 0.0.79 with this candidate.
- **What was erased can still come back in some rare ways (#8829),** such as an extract of an erased EHR that is imported under another id. Keep a list of what you erased.
- A dump does not say that a merge of a record was undone (#8843).
- **Item tags, the documents of a CONTRIBUTION, a revision history and an extract can still come incomplete, without a word,** when the access settings of the EHR change during the request (#8854, read in the code, not run).
- The erasure of a party still reads the whole archive of the party store, and can answer `503` on a large one (#8785).
- An image of an erased record can stay in the object store when it cannot be deleted, and only the log says so (#8718).
- **Some rules of a template are not checked:** an open slot that demands several fillers takes one (#8751), a name outside a closed list is taken (#8766), a container the template says nothing about is not counted (#8768), and in ADL 2 the zone and the numbers of a date pattern are not looked at (#8787).
- AQL takes `P12M` for less than `P1Y` (#8784).
- Under `stable`, archetypes and templates are still judged by RM 1.2 (#8655).
- A policy you make stricter while an import runs, or while a CONTRIBUTION with more than compositions is checked, does not decide that one (#8602).

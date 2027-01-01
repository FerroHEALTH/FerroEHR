# 6.0.0-rc23

6.0.0-rc23 replaces 6.0.0-rc22. It is a test build and no production release. Everyone who runs a candidate should move to it, and first of all who lets FerroEHR follow a patient index such as FerroPIX; rc22 gets no repair.

**Who has to act, and what to do:**

1. **You receive messages from a patient index (`[pix]`).** Stop every server of rc22 before the migrations run, and upgrade FerroEHR before FerroPIX 0.0.80. Have a data steward ready that day. Afterwards read `ferroehr pmir list --operator <name>` and work through what it still shows: until then a record can show one patient's results at another (#8840).
2. **Patients sign in here, or somebody represents them, and you have a patient index.** From now on a merge of such a patient waits for an administrator, without a time limit. Name who looks at the list, and read `standing_merges` and `several_pseudonyms` once: they show merges that were applied before without asking anybody (#8867, #8869).
3. **You ran `ferroehr party-binding refill`, or your store began on rc1, rc2 or rc3.** Patients may not be found by their number. Run the refill once under this release, and plan the time for it (#8881).
4. **You come from rc21 or earlier.** Do first what the page of [6.0.0-rc22](https://github.com/FerroHEALTH/FerroEHR/releases/tag/v6.0.0-rc22) asks, above all for a connection pooler, and read its security notices.

Everyone else stops the servers, makes a backup and upgrades. There is no new setting you must add.

What is new since 6.0.0-rc22:

- **For doctors and nurses: two patients who were taken apart no longer share a record unnoticed.** While nobody knows whose it is, whoever opens it is told (#8840, #8857).
- **For doctors and nurses: a record says when documents can be missing** because a merge of two patients still waits for an administrator (#8877).
- **For patients who sign in: a new or corrected patient number reaches them.** Before, FerroEHR refused each such message (#8867).
- **For data stewards: documents of another patient can be moved** to the record they belong to, each with who decided it and why (#8847, #8864).
- **For operators: one refused patient no longer holds back the others** of the same message, up to fifty of them (#8865).
- **For operators: a refill keeps the patients' numbers.** Before, no patient was found by their number after it (#8881).
- **For who builds on the API: a search over all patients stays fast** on a connection that has run it before (#8870), and so does opening one composition by its uid in a query (#8876).
- **For users of the viewer: the access log names who looked,** a number asks for its unit, and a letter says what kind of party wrote it (#8891).

### Before you upgrade

1. **Run `ferroehr config check` of the new image** on your configuration.
2. **With a patient index, arrange the people.** A data steward answers whose a record is, in FerroPIX. An administrator approves merges of patients who sign in or are represented. FerroPIX's [upgrade page](https://ferropix.eu/docs/operate/upgrades.html) has the query that counts the questions to expect.
3. **With a patient index, leave `[authz.party_binding.patient]` as it is** until this release has started once on your store. After that first start FerroEHR can tell a changed mapping from lost numbers (#8881).
4. **Did you ever run the refill?** Do not run it again under rc22. Plan the time for one under this release: 300,000 patients took 2 minutes and 42 seconds in our test, and a commit of a `PERSON` waits until it ends. With a patient index the numbers then stay closed until the index has confirmed them. At the pace we measured with 4,000 patients that is about 17 minutes for 300,000, and more than four hours for patients from whom the index took a number away (run 53107234303; both totals are calculated).
5. **Set alarms:** the shipped alerts are in `docker/observability/alerts.yml`, and `RecordInDoubt`, `NumberOfTwoPatients` and `PatientMergeWaits` are new.

### While you upgrade

1. **Stop every server of rc22.** `helm upgrade` alone does not: the chart's migration Job runs beside the old pods. Scale the Deployment of FerroEHR to 0 first, and wait until its pods are gone. A server of rc22 that runs on refuses the messages again that the migration puts back.
2. **Then make a backup of each database, and let it end.** With `[recovery]`, copy the journal directory now too. Try in the days before whether you can restore such a backup.
3. **Start the new servers,** and scale the Deployment back if Helm did not. **Wait until `/health/readiness` answers `200`.** Our test store had 300,000 patients of the index, two numbers each, and 600,000 messages: the party migrations `0047` to `0052` took 8 seconds and the first start 6 more, on PostgreSQL 18 (run 53086103992). The migrations after them make new, empty tables and were not timed.
4. **Then FerroPIX, if you run it:** 0.0.80, with every earlier one stopped. The chart and the compose files of this release pin it. [Upgrades](https://ferroehr.eu/docs/dev/upgrades.html#upgrade-ferropix-and-ferrobridge-in-order) has the whole order.

**What the upgrade changes by itself, with a patient index:**

- It works in each message once more that an earlier release refused, the oldest first, for every patient it can. One refused as `unanswered` waits for your retry. How long it takes depends on the index and was not measured.
- It asks the index once about the number of every patient who has a `PERSON`. We calculated about 5 minutes for 100,000 patients with one number each, and the time the index itself needs comes on top.
- It undoes no merge that was applied before.

Without a patient index it changes no record.

**From 6.0.0-rc16 to rc21,** do also what the pages of the candidates in between ask; the steps add up. In our test the databases of rc16 to rc21 moved to it directly (run 53154732967).

**To go back,** restore the backup together with the copy of the journal. No server of rc22 starts on an upgraded database. Keep the newer journal: it alone says what was withdrawn after the upgrade. Do each of these acts again by hand before you let anybody in.

### After the upgrade

1. **With a patient index, run `ferroehr pmir list --operator <name>`** and work through it:

   | The list shows | What to do |
   |---|---|
   | a refused message | `ferroehr pmir retry <id> --operator <name>`, the oldest first. When a later message overtook it, the retry says so and names the next step |
   | `records_in_doubt` | look with a clinician, and have the steward answer in the index. When nobody can tell, move the documents with `ferroehr pmir sort-record` |
   | `waiting` | look at both patients, then `ferroehr pmir approve <id> --yes <digest> --operator <name>` |
   | `numbers_of_two` | have the steward correct the number in the index |
   | `standing_merges`, `several_pseudonyms` | is the merge right, do nothing. Is it wrong, have the index undo it |

   The page on [`[pix]`](https://ferroehr.eu/docs/dev/installation/config-integrations.html#a-record-in-doubt) explains each.
2. **With FerroPIX that runs already, name FerroEHR's client in `subscriber_client_ids`** of its pseudonym domain, in FerroPIX's console or over its operator API. A changed configuration file does not reach a domain FerroPIX has. Without it the feed brings no pseudonym. Give FerroPIX's client the grant `write_care_relationship` first (#8840).
3. **Look at the health page under `patient_numbers`.** `DEGRADED` with numbers that are lost asks for one refill: stop every server, run `ferroehr party-binding refill`, and start them again (#8881).
4. **Was every `PERSON` committed again after such a loss?** Then no start sees it. The page [Upgrades](https://ferroehr.eu/docs/dev/upgrades.html) has the two steps that find a number at the wrong patient.

### What your application notices

| It does | The answer |
|---|---|
| Opens a record that can hold another patient's documents, or miss some | `ferroehr-notices: record-in-doubt=<day>`. Show it: "Documents of this patient can be missing here, and some documents here can be another patient's" (#8840, #8857, #8877) |
| Writes a new document into a record nobody can place | `409`, and the text says why (#8840) |
| Looks for the EHR of a patient whose only record is in doubt | `404` with the same notice (#8840) |
| Looks a patient up by a number while the store cannot say whose it is | an error that says so, and never "no such patient"; a contact point gets `503` (#8878, #8881) |
| Asks as a contact point or a partner who has the number alone, and the index states the number for two patients | no record, with the reason (#8857) |

A query, the read of one document and the write of a document do not carry the notice. Open the record before you rely on a query.

### Known gaps

- **A query does not say that documents can be missing (#8896).** An application that only queries is not told of a record in doubt, a merge that waits or an archived record. Open the record with `GET /ehr/{ehr_id}` first and show its notice.
- **A restriction or a hold does not follow a document that was moved (#8907, by reading, not run).** Set on the old document after `ferroehr pmir sort-record` moved it, it answers with success and does not cover the copy. Set it on the copy too.
- **A restore of the clinical database alone can bring moved documents back (#8908, by reading, not run).** They then stand again in the record they came from, and when the patient index had already answered for that record, nobody is told. Restore all databases from the same moment. If you cannot, look with `ferroehr pmir record-in-doubt <ehr_id>` at each record you sorted, and move the documents again.
- **Who gives a sign-in or a representative after a merge is not told that it opens both records (#8869, by reading, not run).** `ferroehr pmir list` shows it afterwards under `standing_merges`. Look at that list before you give either to a patient who was merged.
- **A patient who waits for a shared number can lose their place (#8863, by reading, not run).** When FerroEHR refuses what the index answers about them, it forgets that they wait, and a third patient can get the number without a notice. A patient the index does not answer for is asked about again without an end.
- **A search over all patients with `matches` is slow when nothing matches and the page is small (#8904).** On about 60,000 compositions it took about 850 ms for a page of 37 or 100 rows, and 9 ms for one of 250 as long as PostgreSQL planned it for its values (PostgreSQL 18, run 53110682543). The answer is right.
- **Changing `[authz.party_binding.patient]` is refused by no start, and patients keep their old numbers (#8882).** After a change stop every server, run `ferroehr party-binding refill` and start them again.
- **A running server does not notice when a connection pooler is changed to transaction mode later (#8885).** Restart FerroEHR after each change of the pooler: the start checks it.
- **5.x gets no repair.** [The 5.x line has ended](https://github.com/FerroHEALTH/FerroEHR/blob/v6.0.0-rc23/SECURITY.md#supported-versions).
- **What was erased can still come back in some rare ways (#8829),** such as an extract of an erased EHR that is imported under another id. Keep a list of what you erased.
- A dump does not say that a merge of a record was undone (#8843).
- Item tags, the documents of a CONTRIBUTION, a revision history and an extract can come incomplete, without a word, when the access settings of the EHR change during the request (#8854, by reading, not run).
- The erasure of a party still reads the whole archive of the party store, and can answer `503` on a large one (#8785).
- An image of an erased record can stay in the object store when it cannot be deleted, and only the log says so (#8718).
- **Some rules of a template are not checked:** an open slot that demands several fillers takes one (#8751), a name outside a closed list is taken (#8766), a container the template says nothing about is not counted (#8768), and in ADL 2 the zone and the numbers of a date pattern are not looked at (#8787).
- AQL takes `P12M` for less than `P1Y` (#8784).
- Under `stable`, archetypes and templates are still judged by RM 1.2 (#8655).
- When you make a policy stricter while an import runs, or while a CONTRIBUTION is checked that holds anything besides compositions, that one is still judged by the earlier policy (#8602).

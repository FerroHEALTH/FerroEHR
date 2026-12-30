# 6.0.0-rc20

6.0.0-rc20 replaces 6.0.0-rc19. Everyone who runs a candidate should move to it. It is a test build and no production release. Its security notices stand on the [advisories page](https://github.com/FerroHEALTH/FerroEHR/security/advisories).

**Four things to know before you start:**

1. **With `deployment.profile = "production"` the server does not start** until you say where it keeps a journal of what is erased, restricted or withdrawn, or that you accept having none (#8361).
2. **Move all replicas together.** A replica of 6.0.0-rc19 does not start again on the upgraded database, and going back means restoring the backup.
3. **Some documents and requests that were taken are refused now.** Look at "What your application notices" and try your senders first.
4. **If you keep images in an object store, look once for lost ones** after the upgrade (#8703).

What is new since 6.0.0-rc19:

- **For operators: a restored backup is not served until what was withdrawn since is in force again.** Erasures, restrictions, opt-outs, holds and ended rights are put back from a sealed journal outside the database (#8361).
- **For operators: a migration that waits for a lock lets others pass.** Reads and commits go on meanwhile, the log says who holds the lock, and after five minutes the start ends with exit status `75` and nothing of that migration done (#8652).
- **For operators: a record with an attested version can be erased.** It was refused. A commit that is under way when the erasure begins goes with it (#8670).
- **For operators: the erasure of one patient takes no image from another.** It could, when a document with the same image was stored at that moment (#8703).
- **For operators: a record that was erased here does not come back by an import.** The import answers `409` (#8709).
- **For patients and those who act for them:** who signs in with HTTP Basic can hold scopes, such as the one to query, and reads who opened the record (#8555).
- **For doctors and nurses: the viewer says more of what it does not show.** It names the other record a patient has after a merge, says when an evaluation was last confirmed, and finds a value stored as "> 300" (#8331, #8612, #8250).
- **For who builds on the API: what a sender states beside a code is kept,** such as mappings and the language (#8567). What RM 1.2 adds works through the whole server (#8618, #8612).
- **For who builds on the API: the newest documents of all records come faster.** A sorted page reads its own rows and no longer more as the store grows (#8471).

### Before you upgrade

1. **Run `ferroehr config check` of the new image** on your configuration. With the `production` profile and no `[recovery]` table it says so.
   - To run as before, add `withdrawals_not_kept` to `deployment.accepts`.
   - To keep the journal, set `[recovery]` **in an update of its own, after the last old server is gone**. The server then asks for a word before it starts: `ferroehr recovery accept-gap --apply --operator NAME`. Make a new backup right after it. [The book](https://ferroehr.eu/docs/dev/database-operations.html#with-a-journal-of-withdrawals) has the steps.
   - With the Helm chart, name `recovery.journalExistingClaim` or accept the gap, or `values-production.yaml` does not render.
2. **Try your senders against a copy** (the table below). A template that allows an event once is the likeliest place.
3. **With FerroBRIDGE from the chart, do three things while the old one still runs.** The chart brings 0.0.48: it needs `system/composition-*.crud`, a grant with the origin `device`, and its new laboratory template in FerroEHR. Without the template every laboratory message is answered `AR`. [Upgrades](https://ferroehr.eu/docs/dev/upgrades.html#upgrade-ferropix-and-ferrobridge-in-order) has the order (#8682).
4. **With the FerroSMART overlays,** stop FerroSMART and save its database before the new one starts. They bring 0.26.1, which holds [seven security repairs](https://github.com/FerroHEALTH/FerroSMART/releases/tag/ferrosmart-v0.26.1). Everybody signs in once more (#8724).

### While you upgrade

1. **Stop FerroBRIDGE if you run it,** and wait until it is gone. Check first that your HL7 v2 senders keep their messages. FerroBRIDGE 0.0.47 does not answer for a FHIR `Patient` beside this release where `annex-x` and `[cdr] demographic` are on; 0.0.48 does.
2. **Make a backup, let it end, and try it.** Pause the chart's backup jobs: a running `pg_dump` makes the start end with `75`.
3. **Stop every server, then start new ones.** This matters most in four cases:
   - with signing on, an old server cannot verify a version that keeps more than a code and a text (#8567);
   - with `spec_profile = "stable"`, an old one marks its writes as released content without looking (#8558);
   - an erasure on an old one can leave data behind or take an image away (#8567, #8703);
   - `sweep-blobs --apply` in a schedule still deletes without looking until it runs the new image (#8703).
4. **Give `helm upgrade` a `--timeout` of `15m`,** above the ten minutes of the migration job.
5. **Wait until `/health/readiness` answers `200`.** The start runs 11 migrations. In our test on PostgreSQL 19 each took less than 10 milliseconds over two million versions, two million commit audits and two million change events in each of the two stores, and the whole step about a second. None rewrites a stored row. Reads or commits wait while a migration holds their table, so for as short a time. What can take long is a transaction of somebody else that holds a table: see the exit status `75` above. From a candidate before 6.0.0-rc19 the earlier migrations run too, and [some of them can take minutes](https://ferroehr.eu/docs/dev/upgrades.html).

To go back, restore the backup. We tried the move on databases that 6.0.0-rc16, rc17, rc18 and rc19 made. The one of rc16 held records, the others were empty.

### After the upgrade

1. **With images in an object store, run `ferroehr db sweep-blobs` once.** It counts the places that name an image which is not there, `--list <FILE>` writes them down, and it changes nothing. [The book](https://ferroehr.eu/docs/dev/beyond-core/s3-multimedia.html#find-versions-whose-blob-is-gone) says what to do with them (#8703).
2. **Try one client of each kind.**
3. **With `spec_profile = "stable"`,** a document of 6.0.0-rc19 or earlier that uses RM 1.2 answers `409`. It is stored, and it is served again with `spec_profile = "development"` (#8558).
4. **With the journal on, watch the health indicator `withdrawal_journal`.** While it cannot be written, a new erasure, restriction, hold or opt-out answers `503` (#8361).

### What your application notices

**Refused now:**

| It holds | The answer |
|---|---|
| A composition with two of an event its template allows once, or other events without the one it makes mandatory | `422` (#8677) |
| A member of a CONTRIBUTION that updates a composition and carries the `uid` of another one | `422` (#8182) |
| An empty text beside the code of a `change_type` or `lifecycle_state`, an empty `description` in a commit audit, an empty text in an attestation | `422` (#8182) |
| A query with an empty `openehr-ehr-id` header, with `ehr_id` in the body, or with an `ehr_id` parameter it does not use. **Before, it answered from every record its caller may read** | `400` (#8182) |
| An export with an empty `item_list`, or empty `criteria` and no `item_list`. **Before, it exported the whole record** | `400` (#8182) |
| An AQL comparison with a day or an hour that does not exist | `400` (#8182) |
| A name written twice in one JSON object; the character `U+0000` anywhere in a request | `400` (#6043, #8661) |
| Under `stable`, content that only RM 1.2 defines | `422` (#8558) |
| An import of a record that was erased here | `409` (#8709) |
| A commit whose image is being deleted at that moment. Send it again | `503` (#8703) |
| A FLAT or STRUCTURED read of a composition with an event the format has no path for, beside another of the same kind that has one | `406` (#8726) |

**Taken now:** a language in any case, such as `pt-PT` (#8621); an empty list where RM 1.2 allows one (#8618); a score without one of its times, where the template lets that time be absent (#8677).

**A FLAT or STRUCTURED read no longer shows one event under the name of another.** This is about you if a client reads compositions in one of these formats, and a template gives one of two events of the same kind no content, such as a "Follow up" beside a "Baseline" with values. A composition with only the "Follow up" was shown as the "Baseline". The stored composition was right, but a client that changed what it had read and wrote it back sent it as the "Baseline". Such a read is answered `406` now. Read canonical JSON or XML for these compositions, and if your clients write FLAT or STRUCTURED back, compare the event names of the versions they wrote with the version before (#8726).

**An order without its description is stored,** where the template lets the description be absent. It was refused with "mandatory node is missing". Whoever sends orders checks at the source that a medicine is named (#8687).

**Some answers change:**

- `COUNT(DISTINCT o)` over an object below a composition gives a higher number where two differ only further down, and `SELECT DISTINCT o` gives one row for each value and not for each place. A stored `OFFSET` then points at another row. Both take longer over many records (#8637).
- The server says ITS-REST `1.2.0` where it said `1.1.0`. A client that compares the two has to change (#8619).
- A change type and a lifecycle state are served with all the sender stated. For versions already stored it is gone (#8567).
- **Where results can be held back from the patient,** they read an entry of their access log about several documents without counts and categories, at all times. Somebody who acts for a patient reads no counts (#8555).

### Known gaps

- **5.x gets no repair.** [The 5.x line has ended](https://github.com/FerroHEALTH/FerroEHR/blob/v6.0.0-rc20/SECURITY.md#supported-versions).
- **What was erased can come back by a restore, a dump or a party in an extract:** a record that was erased after the backup can be imported again (#8721), an older dump brings an erased record back (#8695), and an extract brings an erased party back (#8719). Keep a list of what you erased.
- **After the erasure of a person, the change stamps and the register of the identity feed still name them** (#8686).
- An image of an erased record can stay in the object store when it cannot be deleted, and only the log says so (#8718).
- A document that names an image the object store does not hold is stored without a word (#8712).
- A journal on a volume that hangs is not noticed (#8660), and a hold on a result cannot be released while the journal cannot be written (#8664).
- Under `stable`, archetypes and templates are still judged by RM 1.2 (#8655).
- A policy you make stricter while an import runs, or while a CONTRIBUTION with more than compositions is checked, does not decide that one (#8602).
- An imported folder can lack a reference its client does not see. The object stays (#8603).
- With `[pix]`, a search the patient index refuses for good holds up every message behind it, and no health indicator shows it. The log does.
- **Stop every server before you restore a database.** One that keeps running decides by what it read before (#8571).

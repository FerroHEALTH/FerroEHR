# 6.0.0-rc21

6.0.0-rc21 replaces 6.0.0-rc20. Everyone who runs a candidate should move to it: it closes security faults that every earlier candidate has, and rc20 gets no repair. It is a test build and no production release. Its security notices stand on the [advisories page](https://github.com/FerroHEALTH/FerroEHR/security/advisories).

**Six things to know before you start:**

1. **An application that queries needs a scope to read compositions.** A query its scopes do not cover answers `403`, where it answered no rows (#8752).
2. **More of what a template says is checked.** Some records that were stored without a word are refused now. What is stored stays readable.
3. **The first start can take long on a large store.** Five of its 13 migrations build an index beside the running commits. Start no server of rc20 meanwhile.
4. **A system that feeds coded roles or organisations needs the right to** (#5621).
5. **With FerroPIX from the chart or the compose files, look at the patient numbers whose last day is 31 December 2026,** before that day ends if you can (#8756).
6. **On a PostgreSQL of your own, set `log_error_verbosity = terse`.** FerroEHR warns at start while it is missing. Templates and FLAT or STRUCTURED documents have a largest size now.

What is new since 6.0.0-rc20:

- **For patients and those who act for them:** a patient who is also somebody's representative opens their own record again. They were refused with `403` (#8771).
- **For operators: what was erased stays erased.** An older dump and an extract no longer bring an erased record or person back (#8695, #8719), and the register of the identity feed no longer names an erased person (#8686).
- **For operators: the erasure of a record reads as much beside a large archive as beside a small one.** It could answer `503` each time (#8775, #8785).
- **For operators: a result is not held back from the patient for longer than your longest time,** however often it is held (#8714).
- **For doctors and nurses: the viewer shows allergies first,** also those recorded with version 2 of the allergy archetype. Before, a record that held only such allergies was shown as if the CDR had returned none (#8794).
- **For doctors and nurses: the viewer says which value was refused,** or which of several changes, and it keeps a picked result in sight (#8760, #8761, #8279, #8762).
- **For who builds on the API: records that fit their template are no longer refused** where an open slot stands beside a named entry, or where a template gives alternatives for one value (#8738, #8747, #8748, #8769). The example of a template now holds the empty SECTIONs the template demands; they were left out (#8800).
- **For who builds on the API: some queries read far less.** They are a count or a list by a measured value (#8473), an equality on a text that can be read as a time (#8510), and a query under a policy that asks for a care relationship (#8755, #8767).

### Before you upgrade

1. **Run `ferroehr config check` of the new image** on your configuration.
2. **Give every client with an `aql-` scope a scope to read,** `composition-<template>.r` for the templates it queries. It needs `composition-*.r` where it reads the EHR's own data or finds a patient by number. [Upgrades](https://ferroehr.eu/docs/dev/upgrades.html) lists the cases (#8752).
3. **An application that withdraws a consent needs `composition-*.c`** beside `composition-*.u`: the access settings are written with a CONTRIBUTION now (#8418).
4. **Save the source of each ADL 1.4 archetype you keep nowhere else,** while the old release runs. No address answers it afterwards (#8418).
5. **Move a feed of coded roles to SCIM.** A feed of organisations goes on, but four kinds of its writes answer `403`. Look for two organisations with one identifier (#5621).
6. **Look for records a template no longer admits.** The page on upgrades has the queries for [values](https://ferroehr.eu/docs/dev/upgrades.html#find-the-values-a-template-no-longer-admits), [names](https://ferroehr.eu/docs/dev/upgrades.html#find-the-nodes-under-a-name-the-template-does-not-give) and [internal references](https://ferroehr.eu/docs/dev/upgrades.html#find-the-templates-with-an-internal-reference). Try your senders against a copy.
7. **Look at the patient numbers whose last day is 31 December 2026, before that day ends if you can.** In FerroPIX 0.0.77 a last day that was sent once stands: from the day after it, the number no longer finds the patient. Where it is only the expiry date of a card, have the source send the patient unchanged, with the first day of the number and no last day, once FerroPIX 0.0.76 or later runs. Do the same when the day is past. [The book](https://ferroehr.eu/docs/dev/upgrades.html#upgrade-ferropix-and-ferrobridge-in-order) says how to find them, also from an older FerroPIX (#8756).
8. **If your store is large, time the start on a restored copy.**
9. **Set `log_error_verbosity = terse` on a PostgreSQL of your own and reload it.** The compose files set it. With `csvlog` or `jsonlog` as `log_destination` it changes nothing: choose another destination, or keep that log as patient data. [The book](https://ferroehr.eu/docs/dev/installation/config-server.html#keeping-values-out-of-postgresqls-log) says how, also for a managed database.
10. **Look for templates that are too large.** The limits are far above the templates we know. [Upgrades](https://ferroehr.eu/docs/dev/upgrades.html#find-the-templates-that-are-too-large) has a script to run on a restored copy.

### While you upgrade

1. **If you run FerroBRIDGE or FerroPIX, take [the order of the book](https://ferroehr.eu/docs/dev/upgrades.html#upgrade-ferropix-and-ferrobridge-in-order).** Stop FerroBRIDGE first and wait until it is gone; check before that your HL7 v2 senders keep their messages. FerroPIX stays at its version until FerroEHR and FerroBRIDGE 0.0.49 are up. Then stop every FerroPIX, and start 0.0.77. No earlier one may run beside either (#8756).
2. **Make a backup of each database, let it end, and try it.** Pause the chart's backup jobs: a running `pg_dump` ends the start with exit status `75`.
3. **Set no `statement_timeout` on the migrator role.** One that is shorter than the build of an index ends it, at every start again.
4. **Stop every server, then start new ones.** If you replace them one by one instead:
   - start or restart no server of rc20 while an index is built;
   - erase no EHR through a server of rc19 or earlier (#8693);
   - lift no restriction and no hold through an old server while an EHR is erased (#8785).
5. **Give `helm upgrade` a `--timeout` above the time of the start.** The migration job of the chart stops after ten minutes: raise `migrations.job.activeDeadlineSeconds` when your trial took longer.
6. **Wait until `/health/readiness` answers `200`.** In our test on PostgreSQL 19 the whole step took 8 seconds over two million current versions, two million archived ones, two million archived attestations and 200,000 login keys, with the store in memory. The locks a commit takes waited 0.2 seconds at most (run 52722752335).
   - **The index over the times of the day** reads the node table twice. For 12 million rows, 2.9 GB, it took 2.0 to 2.4 seconds in memory. Larger than memory it was not measured: as an estimate, take twice the size of `clinical.node_hot` over the read speed of your disk, so about 35 minutes for 500 GB at 500 MB a second.
   - **The three indexes over the archive** took 1.2 to 2.2 seconds each for two million rows. As an estimate, expect 20 to 60 minutes for 100 million archived versions.
   - **The other eight** took less than a second each.
   - From a candidate before 6.0.0-rc20 the earlier migrations run too, and [some of them can take minutes](https://ferroehr.eu/docs/dev/upgrades.html).

To go back, restore the backup.

### After the upgrade

1. **Look once at who wrote the coded roles and the organisations.** [Two queries](https://ferroehr.eu/docs/dev/upgrades.html) list them with their committers. Delete a role nobody assigned (#5621).
2. **Look for committers of erased records that an older release left in the shared table.** [The page on physical deletion](https://ferroehr.eu/docs/dev/operations-admin-apis.html#physical-deletion) has the query (#8692).
3. **With images in an object store and a merge of two patients that was undone,** run `ferroehr db sweep-blobs --apply` once the last old server has stopped (#8693).
4. **With FerroPIX,** run `ferropix matching unconfirmed` and have three groups of patients sent again: those whose number has an end, newborns of a multiple birth, and patients who are not of normal confidentiality.
5. **Try one client of each kind.**

### What your application notices

**Refused now:**

| It holds | The answer |
|---|---|
| A query that reads what the caller's scopes do not cover. **Before, it answered no rows** | `403` (#8752) |
| A coded role, or one of four kinds of change to an organisation, from a caller who is no administrator | `403` (#5621) |
| A quantity, a proportion, a count, a date, a time or a duration outside what the template states, where that was not checked | `422` (#8776, #8777, #8778, #8779) |
| A node under a name that none of its siblings has in the template | `422` (#8757) |
| A node beside an internal reference that the template has no place for | `422` (#8763) |
| More entries than an open slot and the named entry beside it allow together | `422` (#8738) |
| A FLAT or STRUCTURED read of a composition whose open slot holds an entry of the same archetype as a named one that is absent. **Before, it was shown under the name of the other** | `406` (#8736) |
| A hold past the register's `max_delay`, or without a reason in `note` | `400` (#8714) |
| An import of a party that was erased here | `409` (#8719) |
| A template over its largest size: 32 MiB of copies in one ADL 2 template, or 128 MiB for a Web Template | `400` at a template upload, `422` at an archetype upload and where a stored one is used |
| A FLAT or STRUCTURED document, or all of one CONTRIBUTION together, with more than 250,000 nodes, or a key with more than 128 segments | `400` |
| An answer in FLAT or STRUCTURED over 64 MiB. Canonical JSON and XML still serve it | `406` |
| A FLAT or STRUCTURED document, or all of one CONTRIBUTION together, whose copies of the names and labels of its template and of the texts in `ctx/` take more than 16 MiB | `400` |
| The generated example of a template with more than 1,000 empty SECTIONs or, as a FLAT document, over 64 MiB, 250,000 nodes or 128 segments in one key, whose copied names and texts take more than 16 MiB, or that takes more than 4,000,000 steps to make | `422` |

**Gone, without an alias** (#8418): `PUT {extensions}/ehr/{ehr_id}/ehr_access` and the read of an earlier version, the check before an import of an extract, the lists and sources of archetypes, and the upload of an ADL 2 archetype to an address of its own. ITS-REST, AQL or a command does each instead, except the source of an ADL 1.4 archetype. [Upgrades](https://ferroehr.eu/docs/dev/upgrades.html) names what to call.

### Known gaps

- **5.x gets no repair.** [The 5.x line has ended](https://github.com/FerroHEALTH/FerroEHR/blob/v6.0.0-rc21/SECURITY.md#supported-versions).
- **What was erased can come back by a restore:** a record that was erased after the backup can be imported again (#8721), and so can what the erasure of a moved document took (#8711). Keep a list of what you erased.
- The erasure of a party still reads the whole archive of the party store, and can answer `503` on a large one (#8785).
- An image of an erased record can stay in the object store when it cannot be deleted, and only the log says so (#8718).
- A document that names an image the object store does not hold is stored without a word (#8712).
- A journal on a volume that hangs is not noticed (#8660), and a hold on a result cannot be released while the journal cannot be written (#8664).
- **Some rules of a template are still not checked:** an open slot that demands several fillers takes one (#8751), a name outside a closed list is taken (#8766), a container the template says nothing about is not counted (#8768), and in ADL 2 the zone and the numbers of a date pattern are not looked at (#8787).
- AQL takes `P12M` for less than `P1Y` (#8784).
- Under `stable`, archetypes and templates are still judged by RM 1.2 (#8655).
- A policy you make stricter while an import runs, or while a CONTRIBUTION with more than compositions is checked, does not decide that one (#8602).
- An imported folder can lack a reference its client does not see. The object stays (#8603).

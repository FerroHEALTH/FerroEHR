# 6.0.0-rc17

6.0.0-rc17 replaces 6.0.0-rc16. It repairs faults that lose or hide data, so everyone who runs a candidate should move to it. New since 6.0.0-rc16:

- **For everyone: records stay open when the patient index is down.** FerroEHR starts and serves records without it. Only a request that names a patient of another domain is refused (#8336).
- **For administrators: an undone merge.** What was written while two patients were merged is named once the merge is undone, and an administrator decides on each document (#8332). A lookup says when a person has another record (#8330).
- **For operators: backup and restore as the book says.** The commands of the book bring back the records, the patient index and its key, and CI tries them when something they use changes (#8340, #8366, #8410). In the viewer a dump, a load and an integrity check of a large repository run to their end; over the API a dump and a load do when the client asks for a stream (#8162, #8163).
- **For operators: a login that cannot change the database** is enough for a server that only checks its schema (#8391).
- **For a new user: the quickstart** goes from an empty folder to a stored document and a query, with the files of the release alone (#8339).
- **A patient's record has a place for a death** (#8399).

Wrong in 6.0.0-rc16, and right now. If people worked with it, tell them:

- **A FLAT or STRUCTURED read could leave out clinical content without saying so:** what stands in an open slot, and the context of a composition under some templates. A read that cannot show everything now answers `406` and names the places; canonical JSON and XML hold it all (#8346, #8348). A client that wrote such a read back stored a composition without that content, so compare what those clients changed with the version before it.
- A second entry was refused under an ADL 2 template that does not write how often the entry may occur (#8406).
- A reader of the change feed was not told of versions it was not served, such as those of a record under a restriction. The feed serves them once the reader may read them (#8334), and says when a reader missed events (#8243).
- A patient identity feed that stood still could miss merges and their undoing for good. It is made up for now (#8342).
- A header of a write that the server could not store was left out, and the write was answered as a success (#8244).
- An AQL node predicate with two names or codes joined by `AND` asked for the last one alone (#8249).
- A damaged archive was loaded in part. It is refused now (#8191).

**Known fault: two patients whose merge was undone can be joined again for a while when FerroPIX holds two subscriptions for FerroEHR and one of them is behind ([#8392](https://github.com/FerroHEALTH/FerroEHR/issues/8392)).** It lasts until the undoing arrives over the second subscription too. An upgrade of FerroPIX from before 0.0.72 can leave two: keep FerroEHR stopped during that upgrade, give its old subscription to its client in FerroPIX (`POST /operator/subscriptions/{id}/client`), and start FerroEHR after that. If there are two already, end the one without a client once `GET /operator/deliveries` no longer lists it. We read this in the code and did not see it happen.

**Known fault: for some AQL queries the access log does not say whose data was read.** The log then holds who asked, when and how many rows, and the person concerned does not find the query in their own access log. It cannot be established afterwards whose data such a query read.

- **Queries over persons and other parties** (`FROM PERSON`, `FROM PARTY` and the like): no party is named, in every release since 5.1.0. A care relationship that is read is recorded for its patient. The repair comes with the next candidate.
- **`SELECT DISTINCT`:** no record is named, unless the query itself names it by its `ehr_id`. This holds for every earlier candidate and for 5.x too, and there is no repair yet.

Other AQL queries name each record they read, and every read over ITS-REST is recorded. We read this in the code. If you answer patients who ask who read their data, tell them about this limit ([Audit trail](https://ferroehr.eu/docs/dev/audit.html#what-a-querys-record-does-not-name)).

Before you upgrade:

- **Make a backup.** A store of 6.0.0-rc16 is brought up to date by `ferroehr db migrate`, or by the first start.
- **Upgrade FerroPIX to 0.0.73** if you run it, and read its release page first: a key is renamed (#8371). If FerroEHR follows its merges (`[pix]`), the credential of `[pix.endpoint]` also needs the right to read patients, `system/Patient.rs` (#8342).
- **If you use the chart's `values-production.yaml`,** make one new login and one new Secret for each PostgreSQL cluster first ([Upgrades](https://ferroehr.eu/docs/dev/upgrades.html), #8391).
- **The quickstart moves two ports:** FerroTERM to 8092 and Grafana to 3001 (#8338).
- **If you took the data protection page or the control matrix into your own assessment, correct it.** FerroEHR encrypts no single field (#8375).

**If you build on the extensions under `/rest/extensions/v1`: most of them go before 6.0.0, from the next candidate on ([#8418](https://github.com/FerroHEALTH/FerroEHR/issues/8418)).** An application on AQL and ITS-REST runs on any openEHR CDR, and one on our extensions on FerroEHR alone. The issue lists all 133: 70 go, 40 become a command of the server, 16 stay and 7 are not decided yet. It names for each what to use instead. ITS-REST and AQL do not change.

What a client of the API may notice. These requests are refused now, and the answer says why:

- FLAT and STRUCTURED input for which a value was made up: a `_mapping` without `|match`, a feeder audit without `|system_id`, a missing required suffix (#8201).
- A `ctx/` key no longer replaces a language, a territory or a composer the document states itself (#8356).
- A code of another terminology under an ADL 2 template, where the value set is the archetype's own (#8184).
- An XML document that says more than its type holds (#8182).
- A template that breaks a rule the upload let pass (#8190).

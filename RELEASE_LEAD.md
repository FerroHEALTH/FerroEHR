# 6.0.0-rc16

6.0.0-rc16 replaces 6.0.0-rc15. It repairs faults in who has access, so everyone who runs 6.0.0-rc1 to 6.0.0-rc15 should move to it. New since 6.0.0-rc15:

- **For doctors and nurses: whose record is open.** Every page of a record names the patient, also for someone who is no administrator. An archived record says that it is archived (#8277, #8224).
- **For doctors and nurses: results as they were recorded.** A value keeps its bound ("< 5 mg/L"), its unit, its decimals and its normal range, in lists, in a composition and in charts. A chart has an axis, a mark at every value and the time at its true distance (#8171, #8181, #8209, #8255).
- **For doctors and nurses: forms that keep what is there.** A draft stays a draft until you complete it, and an edit keeps the state and the author of what it replaces. After a lost answer the viewer looks whether your change was saved (#8234, #8253, #8221, #8313).
- **For administrators: the access policy.** You see the policy in force and its versions, and change it with every change shown before you save. The audit categories and the access delay have the same pages (#7922, #7923, #7924, #8032).
- **For administrators: the audit trail.** You open one audit record, filter on a patient, see how each delivery is doing, and read a record's access log over any period (#7877, #8005, #7867, #8156).
- **For administrators: care teams and relationships.** You add, change and end a membership of a care team, and the page says beforehand whose records the person can then open. You add a relationship between two parties (#8123, #7941).
- **For administrators: terminology and exports.** You look up a code, walk its hierarchy and see the codes of a value set. You export the rows of a query, a record and its access log (#7902, #7904, #8031, #7780).
- **For operators: the server in the viewer.** You see what the server does now and the settings it runs with, change its log level, archive and restore records, and dump and load the repository (#7917, #7919, #7921, #7780).
- **For operators: HTTPS for the quickstart.** A Caddy overlay serves the viewer and the API over HTTPS on one host name (#8108).
- **For who builds on the API.** AQL reads the committer of a version, answers a `VERSION` without a class below it, and tells an entry about the patient from one about a donor. The audit search takes a `POST`, so no patient stands in the address (#7879, #8126, #8198, #8006).

Wrong in 6.0.0-rc15, and right now. If people worked with it, tell them:

- The viewer showed a result stored as "< 5" as "5". A result that is a text, an ordinal, or a yes or no was an empty cell (#8171, #8181).
- An entry about a donor, a foetus or a relative read as one about the patient. A cancelled order stood among the active ones, and a refuted or past problem without an end date among the active problems (#8192, #8311).
- The access tab left out which operations, exceptions and periods a restriction names, so it could read as wider than it is. The CDR always decided by the whole restriction (#8226).
- An archived record looked like an empty one, and a search by name did not find its patient (#8224).
- One time in an unusual form, such as a month alone, made a page of the record fail (#8217).
- Someone who is no administrator saw a refusal where the patient's name belongs (#8277).
- The archetypes, a record's legal marks and a record's access log showed a refusal on every CDR (#8140).
- Where two namespaces use the same patient number, the audit trail could name the wrong patient, and an export asked for by that number alone could hold the other patient's record. Such an export is refused now and asks for the `ehr_id` (#8259, #8261).
- The check of the access log could call the tombstone of an erased entry modified when it was not. It verifies again (#8304).
- Some reads of a record under a restriction of processing (GDPR Art. 18) still answered: the EHR itself, its contributions and its tags. Every read is refused now (#8046).

Before you upgrade:

- **Make a backup and pick a quiet moment.** The first start builds new indexes and corrects commit times. Every commit to an EHR waits while the indexes are built: 0.11 seconds in our one measurement, over 200,000 versions. The correction took 11.4 seconds more and holds back only a write to a version it corrects. Both grow with your store, so time them on a copy first ([Upgrades](https://ferroehr.eu/docs/dev/upgrades.html)).
- **If you imported records or parties from another system, or changed `[api] system_id` or the public address:** the first start brings parties and the access settings of records to their newest version, so who has access can change. List first what will move: `SELECT vo_id, kind FROM party.vo_head WHERE head_sys_version <> trunk_head_sys_version;` and the same on `clinical.vo_head` with `AND kind = 'EHR_ACCESS'` (#8318).
- **During a rolling upgrade, import no record and load no archive** (#8292). When the last old replica has stopped, restart one of the new ones (#8318).
- **If FerroPIX tells your server of merges (`[pix]`), keep FerroEHR down for less than eight minutes.** FerroPIX tries a message about a merge or its undoing ten times, over about eight and a half minutes with its default settings. Then it gives that message up and stops the feed. When you switch the feed on again, it goes on with the next message and does not send that one again. Was FerroEHR down for longer? Look whether the subscription in FerroPIX stands on `error`, and compare the merges and separations of that time with FerroEHR (FerroHEALTH/FerroPIX#1264).
- **The viewer's `[cdr] timeout` must be under 30 seconds,** or the viewer does not start. The default is 20 (#8090).
- **If your stack runs FerroPIX or FerroSMART, back up their databases too.** Both change their store at the first start (#8098, #8099).
- **If you use a FerroSMART overlay,** run `bash docker/ferrosmart/secrets.sh` again first. A configuration file of your own needs the `[ferrosmart.interaction]` table (#8099, #8293).
- **If you copied the ZITADEL overlay,** move the ZITADEL server and its login to v4.23.2 together. That release closes two account takeovers in the login (#8099).
- **If the Helm chart runs FerroBRIDGE for you,** two settings under `bridge.config` change: `facade.packages` takes the place of `facade.summary.packages`, and `etl` needs a `time_zone`. Load no OMOP database before FerroBRIDGE 0.0.44, because this version loads "< 5 mg/L" as exactly 5 (#7817).
- **If your terminology server reads files of your own,** add the two files of `docker/terminology/hl7/`, or the viewer has no care role to choose (#8110).
- **If you mark a legal name with a word of your own,** such as "Wettelijke naam", add it to `[authz.party_binding.patient] legal_purposes`. Without it a person with several names is shown without a name (#8282).

After the upgrade, look at who has access:

- Compare the active users and their roles with your identity provider, if it writes them over SCIM. Set an alert on `scim_deactivations_refused_total` (#5625).
- Compare the care roles and organisation types in use with the value sets you bound. Codes that are stored already are not checked again (#6078).
- If your patient index (PMIR) undid a merge after the surviving identity was merged again, check that each record stands with its own person. The upgrade moves none that already stands with another (#5693).
- Look at the parties the first start moved. The log says how many (#8318).

What a client of the API may notice. These requests are refused now, and the answer says why:

- An interval without `lower_unbounded` or `upper_unbounded`: `400` (#8186).
- Content of an archetype the template does not name, or a code of a terminology the template excludes: `422` (#8185, #8184).
- A FLAT or STRUCTURED ordinal by its code alone, when the template does not give its number (#8050).
- A request that can be read in two ways, such as a query parameter given twice, a folder path that fits two folders, or a version number alone in `If-Match`: `400` (#8187).
- A change that names the version it follows with another system id than it was created under. A tag on a version named that way: `404` (#8245).
- An AQL path below a version's committer, id, system or contribution that FerroEHR does not know. It answered the part above it. Write `v/contribution/id/value` for `v/contribution` (#7879).
- A search of the patient list by name or birth date where no path is configured for it: `400`. It answered an empty list (#8231).
- A code an access rule rests on, such as a care role, unless the terminology server confirms it. A request that turns on a role the server cannot check is a `503` (#6078).

And these answer something else:

- AQL `MIN` and `MAX` over a date give the value as it is stored, so `2024-05` stays `2024-05` (#8247).
- `GET /ehr/{ehr_id}/directory?version_at_time=` also answers a directory that was deleted later (#8242).
- A write that is stored is answered as a success, also when the document asked for with it cannot be read (#8306).

Known gaps:

- **A patient can have two records, and you are told of one.** When the patient index merges two patients who both have a record here, both records stay. A lookup by patient answers one of them and does not say that there is another, so an allergy in the other one is not seen. With `[pix]` configured, an administrator can look for it: the patient's `PERSON` names a `record_subject` for each record, and `GET /ehr` with that reference answers the record that carries it. We read this way in the book and the code and did not run it (#8330).
- The steps for a restore in the book leave out FerroPIX: they save neither its database nor the key it is sealed with. Save both yourself. Without them the records are there and nobody can say whose they are (#8340).
- FerroEHR does not start while FerroPIX does not answer. Do not restart or upgrade it at such a moment. A server that runs keeps serving records (#8336).
- A dump, a load or an integrity check of a large repository can run into the request limit of 30 seconds (#8162, #8163).
- The viewer does not open a composition received from another system (#8314). If you corrected such a composition, a read of the latest version still answers the one you received (#8318).
- A condition in the viewer's query builder takes "< 5" for 5, so a count can be too high or too low. The Cohort page does look at the bound (#8250).
- When a FLAT or STRUCTURED document leaves out a required part, such as the namespace of a reference, some parts still get a value nobody sent (#8201).
- A stored composition with content its template refuses today cannot be corrected in the viewer's form (#8276).
- An object imported from another system that was changed here at two different versions can refuse a further change in a CONTRIBUTION with a `409` that says "superseded", although the change names the newest version. Nothing is lost (#8318).
- On an archived record the page Legal marks names every document "No name, since this record is archived", so two marks look alike. Compare in the access settings before you release one. The record's badges still say "Queryable" and "Modifiable" (#8319).
- Only an administrator can list or search patients in the viewer. Anyone else opens a record by its EHR id (#8281).

Two gaps of the quickstart. We read the ways around them in the code and did not run them:

- The quickstart's viewer saves no document, because the compose file sets no country. Add `FERROEHR_VIEWER__SITE__TERRITORY: NL`, with the code of your own country, to the `ferroehr-viewer` service (#8339).
- To check codes with FerroTERM you need `docker-compose.terminology.yml`, which is not among the files of the release. Take it from the repository at the tag of this release. It asks for port 8090, which FerroPIX has, so start with `FERROEHR_TERMINOLOGY_PORT=8092`. To refuse a code that cannot be checked, set `FERROEHR__TERMINOLOGY__ON_ERROR=refuse`. The book says `true`, and the server does not start on that (#8338).

One more thing to know:

- If your database checks passwords against LDAP over TLS, leave the LDAP option `TLS_REQCERT` at its default, `demand`. With `allow`, a certificate made for it can keep a login busy for up to a minute (CVE-2026-120664). The images and the chart do not use LDAP.

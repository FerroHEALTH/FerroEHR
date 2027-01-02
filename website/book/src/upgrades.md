# Upgrades

How to move a running deployment to a new release, and how long a release is supported.

<!-- toc -->

- **Before you upgrade to v6.0.0-rc22, when your database connections go through a
  pooler:** set it to session mode (PgBouncer's `pool_mode = session`) or connect to
  PostgreSQL directly, for `[database] url`, for every `url` and `migrate_url` you set, and
  for `listen_url`. FerroEHR sets its schema and its limits once for each connection, and
  transaction mode and statement mode do not keep them. Give the pooler at least
  `[database] connection_budget` server connections for each instance. `ferroehr db migrate`
  and the server check this before they change anything and end with exit status `78` and the
  key to change. `ferroehr db migrate` checks the addresses it prepares the schema on and not
  the serving ones: when only those go through a pooler, it passes and the new server then
  refuses. So run `ferroehr db verify` of the new release with the server's configuration
  first. It checks every `url` and `migrate_url` and writes nothing, and when it names a
  missing migration, the check has passed ([What a connection pooler must
  keep](installation/several-instances.md#what-a-connection-pooler-must-keep)).
- **First in v6.0.0-rc22, and before you go to 6.0.0: the grants of each system that
  relays what people did.** A `commit_composition` grant with the origin `relay` now lists
  whose numbers count as a professional's. Until now a system that named only itself could stand in the record
  as the professional who acted.
  - **In v6.0.0-rc22** a grant without the list goes on, and nothing it stored before is
    refused. The log of each start names its `ROLE`, the health indicator `relay_grants`
    reads `DEGRADED` until every grant has a list, and each act stored under it answers
    `ferroehr-notices: professional-not-judged=1`. Under a grant with a list an identifier
    of the type `device` names no professional.
  - **In 6.0.0** a grant without the list names nobody: each such act is refused with
    `403`. An HL7 v2 or FHIR relay then stores nothing. Do every step before you go there.

  Take these steps in this order:

  1. **Add the origin `device`** when the system also sends what names no clinician. That
     is so for FerroBRIDGE when a source sets `device_identifier_issuer`, and when a machine
     writes through its FHIR facade, also when it writes nowhere else. Give its `ROLE` a
     second `commit_composition` capability with the origin `device`, the issuer under
     which the system names itself as `device_identifier_issuer`, and the facilities of the
     first one. Do it while the old release still runs. After the start of v6.0.0-rc22 a
     `PUT` without the list is a `422`, so then add both in one `PUT`. With a list and
     without this capability, every result, visit, allergy and vaccination that names no clinician is
     refused with `422`, and FerroBRIDGE keeps no copy of it.
  2. **Ask which issuers the system named so far**, with the two queries below. Put its
     client in the place of `lab-relay`, and send them as a user who may query every
     record.
  3. **After the start of v6.0.0-rc22, add the list.** Read the `ROLE`, add to its
     `relay` capability one element `professional_identifier_issuer` for each issuer that
     gives numbers to health professionals, as in [A system client](policy-examples.md#a-system-client), and `PUT`
     it back with every capability it has. Copy an issuer exactly as the answer spells it:
     `2.999.8` and `urn:oid:2.999.8` are two issuers. A `ROLE` of an archetype of your own
     needs a place for that element first. From then on FerroEHR refuses to store a
     `relay` grant without one (`422`).

  <!-- relay-issuers -->
  ```text
  SELECT DISTINCT c/composer/identifiers/issuer AS issuer, c/composer/identifiers/type AS type
  FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c
  WHERE v/commit_audit/committer/name = 'lab-relay'
  ```

  <!-- relay-issuers -->
  ```text
  SELECT DISTINCT c/context/participations/performer/identifiers/issuer AS issuer,
    c/context/participations/performer/identifiers/type AS type
  FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c
  WHERE v/commit_audit/committer/name = 'lab-relay'
  ```

  They read the latest version of each document. A row without an issuer stands for the
  documents that name nobody by a number there. A clinician whose issuer never came yet
  is not in the answer: the first act of one is refused with `422`, and the text names the
  issuer to add. An issuer that comes with the type `device` needs step 1. Leave it out of
  the list when it comes with that type alone.

  One issuer can number both, such as the issuer of the tokens a FHIR facade takes. List it
  in both capabilities. Only the type then tells a system from a professional, so a
  system's identifier needs the type `device`, as FerroBRIDGE writes it. One of such an
  issuer without a type is stored with `professional-not-judged=1`. When no grant of the
  client lists the issuer for devices, one without a type counts as a professional's.
  An identifier of the type `Patient` or `RelatedPerson` names no professional either.

  **When patients or their representatives write through the system**, such as through a FHIR
  facade, their documents name them where the professional stands. v6.0.0-rc22 stores them as
  before, with `ferroehr-notices: person-named-as-professional=1`. FerroEHR 6.0.0 refuses
  them with `422`. Before you go there:

  1. Give the `ROLE` of the system a `commit_composition` capability with the origin `person`.
     It lists no issuer and needs the facilities of the first one only where such a document
     names a facility.
  2. Run a release of the system that writes the patient as a `PARTY_SELF` and a representative
     as a `PARTY_RELATED` with the relationship. The notice then stays away.

  A `PARTY_SELF` composer whose `external_ref` names another than the subject of the EHR, or
  names anybody in an EHR without a subject, is refused with `422`, also from a `relay` system
  that names a professional as a performer. Leave the reference out.

  These two queries give the documents of the relay that name a patient or a representative,
  the first as the composer and the second as a performer:

  <!-- relay-persons -->
  ```text
  SELECT e/ehr_id/value AS ehr, c/uid/value AS document,
    v/commit_audit/time_committed/value AS stored
  FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c
  WHERE v/commit_audit/committer/name = 'lab-relay'
    AND (c/composer/identifiers/type = 'Patient' OR c/composer/identifiers/type = 'RelatedPerson')
  ORDER BY v/commit_audit/time_committed/value
  ```

  <!-- relay-persons -->
  ```text
  SELECT e/ehr_id/value AS ehr, c/uid/value AS document,
    v/commit_audit/time_committed/value AS stored
  FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c
  WHERE v/commit_audit/committer/name = 'lab-relay'
    AND (c/context/participations/performer/identifiers/type = 'Patient'
      OR c/context/participations/performer/identifiers/type = 'RelatedPerson')
  ORDER BY v/commit_audit/time_committed/value
  ```

  They read the latest version of each document and miss an identifier without a type. A
  document that also names a clinician is right as it is.

  **Find what stands under a system already.** This query gives the documents of the relay
  that name a system as the composer:

  <!-- relay-devices -->
  ```text
  SELECT e/ehr_id/value AS ehr, c/uid/value AS document,
    v/commit_audit/time_committed/value AS stored
  FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c
  WHERE v/commit_audit/committer/name = 'lab-relay' AND c/composer/identifiers/type = 'device'
  ORDER BY v/commit_audit/time_committed/value
  ```

  One stored while the client had no grant with the origin `device` was taken for the act of
  a professional. A document that names its clinician as a performer is right as it is.
  The query misses a system whose identifier has no type; ask for that one by its issuer. It
  also misses a version that a later one has replaced.
- **With an identity feed, upgrade FerroEHR before FerroPIX v0.0.80, and read afterwards what is
  still refused.** When a steward took two patients apart, v6.0.0-rc22 and earlier refused the
  message as `pseudonym-held`, and the record they shared went on opening by the first one's
  number. **Stop every server of v6.0.0-rc22 or earlier before the migration runs.** An old one
  refuses the messages again that the migration puts back. On Kubernetes the chart does not stop
  them for you: its migration Job runs beside the old pods, whatever `strategy` says. So run
  `kubectl -n ferroehr scale deploy/ferroehr --replicas=0` first, wait until the pods are gone,
  and then upgrade. With autoscaling, or when no pod starts after it, scale up again yourself.

  The new server works each refused message in once more by itself, the oldest first, for every
  patient it can. One refused as `unanswered` waits for your retry. **Until that is done, such a
  record still shows one patient's results at the other.** Then read
  `ferroehr pmir list --operator <name>`. Retry each message it still shows as refused, whatever
  the reason, the oldest first: `ferroehr pmir retry <id> --operator <name>`. That matters most
  when an old server ran beside the migration. The list also names the records that wait for a
  steward:
  [a record in doubt](installation/config-integrations.md#a-record-in-doubt).

  The party migrations `0047` to `0052` write every row of the identity feed's patients, and the
  first start writes every patient number. With 300,000 patients, two numbers each and 600,000
  messages, the migrations took 8 seconds and that start 6 more, on a CI runner with PostgreSQL
  18 ([run 53086103992](https://github.com/FerroHEALTH/FerroEHR/actions/runs/53086103992)).
  Then the messages put back are worked in before the new ones, each with its questions to the
  Registry. How long that takes depends on the Registry and was not measured.
- **Merges of an identity feed applied up to v6.0.0-rc23: confirm them before you switch a portal
  on.** A `PERSON` that holds a record joined by a merge no administrator confirmed is given
  no new sign-in and no new representative: the write is refused with `409`. After the upgrade
  every merge an administrator approved is confirmed, and **every other one is not**. Sign-ins and
  representatives that are there stay, and nobody looks at them again by this rule: read
  `standing_merges` and `several_pseudonyms` in `ferroehr pmir list --operator <name>` for those.
  Look through the merges, have the wrong ones undone at the Registry, and confirm the rest, one by
  one or all until a moment:
  [a merge nobody confirmed](installation/config-integrations.md#a-merge-nobody-confirmed). Do it
  before a dump and load as well: the dump does not hold the merges. Stop the older servers
  first: an older one does not ask.
- **With an identity feed, a message refused as `contested` is applied by itself after the
  upgrade**, but for a patient a later message names that was applied, refused as
  `unanswered` or settled since. The server
  asks the Registry for each of its patients first. Read
  `ferroehr pmir list --operator <name>` afterwards: `numbers_of_two` names who still has
  [a number of two patients](installation/config-integrations.md#a-number-of-two-patients).
  Have the Registry send the patients of a message still listed as `contested` again, or
  retry it with `ferroehr pmir retry <id> --operator <name>`. A retry of one that a later
  message overtook answers with a conflict: settle that one.
- **With an identity feed from FerroPIX, look whether it brings pseudonyms.** FerroPIX sends them,
  and the word that one is in question, only to a client named in the domain's
  `subscriber_client_ids`, which is empty by default. Name FerroEHR's client there after this
  upgrade, in the console of FerroPIX or over its operator API: a changed configuration file does
  not reach a domain it holds already ([`[pix]`](installation/config-integrations.md#pix)).
- **First in v6.0.0-rc22: look at the provisional professionals once**, if you allow
  `create_at_login`. A professional is created at the first login only by a grant that names
  who they are ([Just-in-time admission](policy-examples.md#just-in-time-admission)).
  1. After the start, run `ferroehr party-binding check`. The entries of `provenance` with
     `by` = `jit` are every `PERSON` that a first login created, of any age. Those under `unnamed`
     come first: their issuer has no grant that names its professionals. Each stays bound as
     it is. End one who is no professional with SCIM `active = false`. A site without SCIM
     deletes the `PERSON` through the Demographic API. The login is then refused. When it is to open the person's own record, delete the `PERSON`, through SCIM or
     the Demographic API, and register the person anew without a professional `ROLE`.
  2. Then add to each `ROLE` that the log of the start names a group, a role or an identity
     provider that professionals alone have. Until you do, a new professional whose token has
     no `fhirUser` is refused at the first login with `403` and `refused-unbound`. Once the
     grant names them, `unnamed` is empty.
     A login whose `fhirUser` names a `Person` is refused under every grant, and the log says
     `fhir_user_names_a_person`. Let the issuer name a `Practitioner` for your staff, or register
     them through SCIM or the Demographic API. A `PERSON` registered so binds as before.
  3. Check that the group, the role or the identity provider of every `create_at_login` grant
     is one that professionals alone have. FerroEHR takes each login that has it for one.
- **Patients not found by their number, up to v6.0.0-rc22.** `ferroehr party-binding refill`
  emptied the table in which a contact point's patient and the patient index's feed are looked
  up by number. So did a first start of v6.0.0-rc4 or later on a store that v6.0.0-rc1, rc2 or
  rc3 wrote, a first start after an archive load into a new store, and the first start after you
  added the first person or group template to a mapping that named only the patient. The `PERSON`s kept their
  numbers, and a lookup by EHR id went on.

  **If your store lost them, run the refill once under this release.** The start says so in the
  log, and the health page reads `DEGRADED` under `patient_numbers`. Until the refill a look-up
  by number is refused with an error, and no message of a patient index is applied. Stop every
  replica, run `ferroehr party-binding refill`, and start them again. The refill writes the
  numbers from the stored `PERSON`s. Until you upgrade, do not run it.

  Where the feed of a patient index has sent messages, the restored numbers stay closed until
  the index has said whose they are, because one it took away meanwhile still stands in the
  `PERSON`. See [numbers closed after a refill](installation/config-integrations.md#numbers-closed-after-a-refill).

  **Plan the time.** The refill of 300,000 patients took 2 minutes and 42 seconds on a CI runner,
  and a commit of a `PERSON` waits until it ends. Then the running server asks the index about
  eight patients at the same time. 4,000 patients with one number each took 13 seconds against an
  index that answers in 20 milliseconds. At that pace 300,000 take about 17 minutes. More numbers
  or a slower index take longer. A patient the index took a number away from opens after they were
  read back. That goes one patient after the other with a pause of 50 milliseconds, so more than
  four hours for 300,000. Until a patient opens, their EHR id, their pseudonym and a care
  relationship find the record. A contact point that asks by the number gets a `503`, and who has
  the number alone, in an emergency too, finds no record. Nothing is to be done but for those who
  stay closed.

  Do not change `[authz.party_binding.patient]` before this release has started once on your
  store, under the mapping it has now. From that start on the store knows which numbers it had,
  so a refill after a change of the mapping closes nobody. Before it, a changed mapping cannot be
  told from a loss.

  **If every patient's `PERSON` was committed again since the loss**, the store has all its
  rows. Neither the start nor the refill sees that it ever lost them, and no number is closed. A
  number the index took away meanwhile then still opens the old patient's record. So if you ever
  ran that refill, or had such a first start, with the feed on:

  1. Run `ferroehr pmir read-back --operator <name>`. It reads every patient the feed ties to a
     `PERSON` back from the index, and takes out each number that is no longer theirs. It does
     not read a `PERSON` the feed ties to nobody.
  2. Run this statement. It lists the `PERSON`s that carry one number together, which a number
     moved to another patient leaves behind. Compare each with the index, and take the number
     out of the `PERSON` it does not belong to:

     <!-- a-number-of-two-persons -->
     ```sql
     SELECT issuer, array_agg(DISTINCT holder_id ORDER BY holder_id) AS persons
       FROM party.binding_patient_identifier
      WHERE sign_in IS NOT TRUE AND lifecycle_state IN ('532', '553')
      GROUP BY issuer, value
     HAVING count(DISTINCT holder_id) > 1;
     ```

  This statement counts the live patients and those with a row, for the default patient
  template. A patient whose `PERSON` carries no number has no row either:

  <!-- patients-with-a-number -->
  ```sql
  SELECT count(*) AS patients, count(b.holder_id) AS with_number
    FROM party.vo_head h
    JOIN party.version v ON v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version
    LEFT JOIN (SELECT DISTINCT holder_id FROM party.binding_patient_identifier) b
           ON b.holder_id = h.vo_id
   WHERE h.kind = 'PERSON' AND h.lifecycle_state IN ('532', '553')
     AND lower(v.body::jsonb #>> '{archetype_details,template_id,value}')
         = lower('openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0');
  ```

- **Before you upgrade to v6.0.0-rc21, save your ADL 1.4 sources.** From that release on
  no address answers the source of a stored ADL 1.4 archetype. While the old release still
  runs, `GET {extensions}/definition/archetype/adl1.4` lists them and `GET
  {extensions}/definition/archetype/adl1.4/{archetype_id}` answers one. Save each that you
  keep nowhere else. The upgrade deletes none, and compositions are not affected.
- **With a [journal of withdrawals](database-operations.md#with-a-journal-of-withdrawals), stop
  every server of v6.0.0-rc21 or earlier before the first newer one starts, and copy the
  journal directory with the backup you take.** The newer release writes kinds of line the
  older one cannot read, for every EHR that was erased and for a document that was erased with it. An
  older server beside it would take the journal for damaged and refuse withdrawals.
  **The way back to v6.0.0-rc21** is the backup from before the upgrade together with that copy
  of the journal: neither works with the other's newer half. Keep the newer journal, since it alone says what
  was withdrawn after the upgrade: do each of these acts again by hand before you let people in.
- **The same holds for the way back to v6.0.0-rc23 or earlier, once a document was moved out of a
  record.** The journal then names that document, in a line those releases cannot read: they say
  that it is damaged and do not start (read in the code, not tried). So stop every one of their
  servers before the upgrade and copy the journal directory with the backup. Go back with those
  two together, and never run `recovery accept-gap` because of such a line: it would give up a good journal.
- **The register of erased documents starts with what the store and the journal still know.** The
  upgrade takes each document that a record still names as erased, with the time of the upgrade.
  With a journal of withdrawals, the first start takes the ones that only a line names, so start
  the server once before you load an archive. Three kinds are in neither: a document
  whose first record was erased as well on a store without a journal, one whose line is older
  than `keep_days`, and one whose first record was gone when v6.0.0-rc22 or v6.0.0-rc23 wrote its
  line. Such a line says `erased` and does not say that it was a document, so the server does not
  register it as one. For these, go through your own list of erasures before you load an older dump.
  In a rolling upgrade, import nothing and load nothing through a replica of v6.0.0-rc23 or
  earlier: it does not ask the register.
- **An import now reads whose an extract is.** An extract of an EHR that was erased here is refused
  with a **409** under every `ehr_id`. Until now it went in under another one. An extract whose
  manifest and `owner_id`s name different EHRs is refused with a **400** that names what was
  read. An `owner_id` that is the UUID of anything else than the source EHR, such as the sending
  system, gets that **400** too: ask the sender to write the id of the source EHR there.
- **The upgrade itself erases content, and only the backup brings it back.** Where a document was
  moved twice after undone merges and the last record was erased, v6.0.0-rc21 left its content in the
  first one. The migration empties it there, also under a restriction of processing. When you offload
  images, run `ferroehr db sweep-blobs --apply` once after the upgrade: the migration cannot reach
  the object store.
- **After a restore a record can be held for you.** A journal line of v6.0.0-rc21 or earlier does not
  say whether a document of an erased record had moved on to another patient. Where the backup shows
  that one may have, the replay keeps the record under a restriction, the server starts, and a person
  decides ([A record the replay holds](database-operations.md#a-record-the-replay-holds)). A restore
  of a backup made after the upgrade has no such line for what was erased since.
- **The erasure of an EHR answers `409` where v6.0.0-rc21 erased:** a restriction of processing is in
  force in it, or on a document that was moved into it, in the record it came from. Decide with the
  person who asked for the restriction, lift it, and send the erasure again
  ([Physical deletion](operations-admin-apis.md#physical-deletion)).
- **Upgrade in place within v6; the migrations are append-only.** A released
  migration is never edited again, so a database created by an earlier v6
  release takes the new release's migrations on top of the ones it already
  carries. The server
  records the checksum of every applied migration and refuses to start against
  a database whose recorded checksums differ from the files it carries
  (`migration 1 was previously applied but has been modified`), which is why
  editing one would lock every existing installation out of its own database
  rather than revise its history. A correction ships as a new migration, and a
  CI guard fails any pull request that modifies, renames or deletes one the
  base branch already has. A rolling upgrade must still stay compatible with
  the _previous_ schema for the window in which both versions run: additive
  changes first, destructive changes a release later.

  A database a version before 6 made is not upgraded: version 6 needs a new, empty one.
- **Sweep for stale decomposition after a release that changes how content is
  decomposed.** The version body is unaffected and every read serves it
  correctly; what is stale is the decomposed index over it, which a
  row-level query predicate depends on. `ferroehr integrity verify`
  reports each such version as `stale_decomposition` and
  `ferroehr integrity rebuild-nodes`, run once unscoped, rewrites the
  rows from the stored document. The changelog names the affected object type
  at each release that needs it. Both commands are on
  [Storage integrity](storage-admin-apis.md#storage-integrity).
- **Memberships move once, at the first boot of 6.0.0.** A store written by an
  earlier 6.0.0 pre-release holds each membership (`member_of`, and a Group
  membership of the membership archetype) in its member's party version. The
  first replica to boot after party migration `0021` stores each as a
  relationship of its own, committed by the server in one CONTRIBUTION per
  party, and the other replicas wait for it; a party it cannot move is
  logged by its id and moved at the next boot. A moved membership keeps the
  writer of the version that held it, so caller facts, Group members and
  access decisions are the same before and after. Loading an archive written
  before runs the same step once the archive's parties are in.
- **Import and load after a rolling upgrade to 6.0.0-rc16, not during it.** The
  clinical migration `0021` and the party migration `0025` give every version
  the commit time of its audit, which a query on `commit_audit/time_committed`
  reads. A replica of the earlier release that imports an EHR extract or loads
  an archive after they ran stores times that can differ from the audit's.
- **A commit is held to the occurrences of a single event.** Where a template allows an
  event at most once, a composition with two of it is refused with `422`, where it was
  stored before. A second event under another name counts too, unless the template tells
  events of one node id apart by name. Where the template makes the event mandatory, a
  history that holds other events and not that one is refused in the same way. A history
  with a `summary` and no `events` is accepted as before, where the template lets `events`
  be absent. FLAT and STRUCTURED input works as before: the server makes the event. A
  stored version stays readable and exportable, an import keeps what it received, and a
  new version of it has to meet the template (#8677).
- **An order that names no medicine can be stored.** A commit asks for a template's
  mandatory nodes only where the container that holds them is there. Where the template
  lets the container be absent (existence `0..1`), as most do for `ITEM_TREE.items` and
  `INSTRUCTION.activities`, a composition without it was refused with `422` and is stored
  from now on. An order with only its narrative is one case. An order whose description
  has no items at all is another, also where the template makes the medicine mandatory; a
  description that holds another item and no medicine is still refused. If you relied on
  the refusal, check it in the application that sends the orders. A template whose
  existence for the container is `1..1` has the server refuse it. The same holds for a
  party of a mapped template: a `PERSON` whose identity details hold no item is
  `complete` now, also over SCIM, unless the template states that `items` has to be
  there (`items existence matches {1..1}` in ADL 2) (#8687).
- **More constraints on a value are checked.** A value outside them is refused with `422`
  now, and the refusal names what the template allows. Stored versions stay readable, and a
  new version of one has to meet the template.
  - An ADL 1.4 template that lists the units of a quantity as plain text, or gives its
    magnitude or precision a plain range, had no effect. Most tools write the other form,
    `C_DV_QUANTITY`, which was checked before (#8776).
  - A closed list of texts that a template gives for the `value` of a coded text, and in
    ADL 2 a regular expression on it, had no effect (#8776).
  - A lower limit that an ADL 1.4 template leaves out of a range of whole numbers, as in
    `|>0..100|`, was accepted as a value itself (#8777).
  - A negative duration counted as a positive one in a range. `-P1Y` is refused where the
    range starts at `P0D`, and `-P3M` is accepted where it starts at `-P1Y`. In ADL 2, the
    range and the pattern of a duration, and the range of a date or a time, had no effect
    (#8778).
  - A date, a time or a duration is refused only where it is certainly outside. `P12M`
    meets a range that starts at `P1Y`. Between months and days the length of a month is an
    average, and a difference within its rounding is accepted: `P1461D` meets `<=P4Y`. A
    date and time counts by its instant, so `2005-05-20T00:30:00+01:00` is the day before in
    UTC. A partial date is accepted when some day in it lies in the range, and so is a time
    in another zone than the limit, or with a zone where the limit has none. A part of a
    second counts: `17:00:00.5` does not meet `<=17:00:00` (#8778).
  - Where an ADL 1.4 template gives a date, a time or a duration several constraints, a
    value has to meet one of them, its pattern and its range (#8778).
  - The precision of a proportion was not held to its range, and a proportion of whole
    numbers (`is_integral`) took others. A template that sets `is_integral` to false refuses
    nothing by it (#8779).
  - [Find the templates and the records](#find-the-values-a-template-no-longer-admits)
    before the upgrade.
- **A second node under another name counts.** Where a template allows a node at most once
  and no sibling shares its node id, two of it are refused with `422` whatever their
  names, and the content of each is checked. A second one under another name was stored
  unchecked before. Stored versions stay readable, and a new version of one has to meet
  the template (#8688).
- **An open slot beside a named entry has its limit.** Where a template names an entry and
  has an open slot with a limit beside it that takes the same archetype, more entries of
  that archetype than both allow together are refused with `422`, also where the named entry
  is there and only the slot is over its limit. As many as the slot has no room for have to
  meet the rules of the named entry, whatever they are called. Nobody checked either
  before where the named entry was there. Stored versions stay readable, and a new version
  of one has to meet the template (#8738).
  Where the template lets the named entry repeat, a filler of the slot that meets its rules may
  be either, so a code in it that only a terminology server can judge is now listed in the
  notices of the version with the reason `may-fill-slot`. Nothing was listed for it before.
  In a rolling upgrade, a replica of v6.0.0-rc20 or earlier answers the
  [notices](using-the-api/resources.md#codes-nobody-could-check) of a version with an error
  where a code in them has the new reason `may-fill-slot`, and a `ferroehr dump` of that
  release stops at the EHR that holds it. The version itself is read as before. Replace the old
  replicas, and dump with the new release.
- **A node is refused under a name none of its siblings has.** Where a template gives two or
  more nodes of one id a fixed name each, a node of that id under any other name was stored
  unchecked. It is refused with `422` now, in a draft too, and the answer names the node id,
  the place and the names the template gives. An entry that an open slot beside them takes
  goes to the slot. A name with a number behind it, as "X #2" beside "X", is another name and
  is refused too. Where the template names the node by a term of its archetype, a coded
  name with that code is accepted in any words. A template with names in plain text admits
  those texts only, so an application that translates them needs a template in that language.
  Stored versions stay readable, and a new version of one is refused in the same words until
  the name is right. [Find them](#find-the-nodes-under-a-name-the-template-does-not-give)
  before the application does (#8757).
- **The zone and the numbers of a date or time pattern are checked, from the release after
  v6.0.0-rc23.** A pattern that ends in a zone requires that zone: `±hh` the hours only,
  `±hh:mm` and `±hhmm` the hours and the minutes, `Z` the letter `Z`, which the first three
  take too. A number in a pattern stands for itself, so `1995-??-XX` takes dates in 1995 only.
  Neither had an effect before, and a value that breaks one is refused with `422` now, in a
  draft too. A template with `timezone_validity` sees the zone of a compact time such as
  `103000-0500`. Stored versions stay readable, and a new version of one has to meet the
  template. [Find them](#find-the-patterns-with-a-zone-or-a-number) before the upgrade (#8787).
- **With the identity feed on: read the patients back once, from the release after
  v6.0.0-rc23.** An earlier version that stopped while it worked in a message could leave out
  what the patient index stated beside that message, and list nothing. Once every server runs
  the new version, run `ferroehr pmir read-back --operator <name>`. It reads every patient the
  feed ties to a `PERSON` from the index again and brings a number that is missing (#8872).

- **A name outside a closed list is refused, from the release after v6.0.0-rc23.** A template
  can give a node a closed list of names, of one name or more. A node under another name is
  refused with `422`, and the answer names the node's place, its id and the allowed names, not
  the name that was sent. That holds for a node alone under its id, for a node beside siblings
  and for the composition itself, and for a draft too. Such a node was taken before unless the
  name was needed to tell siblings apart. A list that the template leaves open (`list_open`)
  refuses nothing. Where the list goes with a term of the archetype, a coded name with that
  code is accepted in any words. FLAT and STRUCTURED have no key for the name of a node: where a
  list of several names lacks the name the archetype gives, write that record as canonical JSON
  or XML (#8947). Look in what your applications write for three things: a
  translated name, a number behind a name as in "X #2", and a composition with a title of its
  own. Stored versions stay readable and are asked for the right name only when a new version
  is written. [Find them](#find-the-nodes-and-compositions-outside-a-closed-list-of-names)
  before the upgrade (#8766).
- **An internal reference in an ADL 1.4 template is read.** A template can point to a node
  elsewhere in the same archetype in place of repeating it. The server now checks such a
  node like the one it points to, and refuses a node the template has no place for beside
  it. Before, that whole attribute was stored unchecked. A template whose reference names
  no single node, or whose references together copy more than 20,000 nodes, is refused at
  upload. One that is stored already stays, but a commit under it, a FLAT or STRUCTURED read
  and its Web Template are answered with `422`; its records stay readable as canonical JSON
  and XML. Most tools write no such reference.
  [Look for them](#find-the-templates-with-an-internal-reference) first (#8763).
- **The viewer of v6.0.0-rc16 takes no `[cdr] timeout` of 30 seconds or more.** An
  earlier viewer had 30 seconds as its own default, so a file may name
  `timeout = "30s"`. Lower it or take the line out, or the viewer does not
  start. A call to the CDR ends after 20 seconds unless the file says otherwise.
- **The viewer waits less long since v6.0.0-rc12.** A session without activity
  ends after 30 minutes, where it was one hour; `idle_timeout = "1h"` under
  `[session]` in the viewer's own file keeps the hour. A request the viewer
  cannot answer in 30 seconds ends with its error page, where it had 60, and
  the limit is no setting any more: the viewer refuses a file that names
  `[server] request_timeout`.
- **A migration runs without a time limit, and steps back from a lock it cannot have.**
  The server applies its migrations over a connection of its own when it starts, without
  the `[database] statement_timeout`, so a long migration is not cut off halfway. Each
  migration file is one transaction, which keeps its locks to its end. Only a file that
  builds an index beside the commits is none, and it makes no read and no write wait.
  - **It waits for a lock.** When a transaction of another session holds a table that a
    file alters, the file waits two seconds for the lock and steps back, so that the reads
    and writes behind it go on. It tries again once that transaction has ended. The log
    names the table, and the process id, the application and the age of that transaction;
    the age needs `pg_read_all_stats` on the migrator role.
  - **It gives up after five minutes**, counted for each file from its first refusal. The
    start ends with exit status `75`. Nothing of that file is applied, and the files before
    it stay. End the transaction or wait for it, and start again.
  - **It holds a lock.** A file that rewrites a table or builds an index keeps others
    waiting until it is done, minutes on a large store. Every 30 seconds the log says which
    file runs, for how long, and on which tables reads or writes wait.

  Who serves meanwhile depends on your installation. Where servers of the earlier release
  still run, they go on. Do not restart one: once a file is applied, an earlier release
  refuses to start on that store, so go forward and not back. With one server that applies
  its own migrations, as in the quickstart Compose file, nobody is served until they are
  done, and after a `75` Compose starts it again until the transaction has ended.

  A `lock_timeout` you set on the migrator role or its DSN takes the place of the two
  seconds, and `0` there waits without a limit.
- **Plan for the migrations of v6.0.0-rc16.** Its first start builds four
  indexes on the commit audits (clinical migration `0020`), three of them over
  every audit in the store. Until the migration ends, every commit to an EHR
  waits, those of replicas on the earlier release included. Reads go on, and
  those that need the audits wait only at the end, while the old index is
  dropped. The clinical migration `0021` and the party migration `0025` correct
  the commit time of versions an import or an archive load wrote. They hold back
  a write only to a version they correct, and no read.

  Measured once, on a GitHub Actions runner, over a store of 200,000 versions
  of one small composition, a hundredth of which had a time to correct:

  | Migration | Took | Holds back |
  |---|---|---|
  | `clinical/0020` | 0.11 seconds | every commit to an EHR |
  | `clinical/0021` | 11.4 seconds | writes to the versions it corrects |
  | `party/0025`, over the same rows | 0.9 seconds | writes to the versions it corrects |

  The times grow with the number of versions, and your disks and data differ.
  Restore a backup into a copy of the database, start the new release against
  the copy, time it, and choose a quiet moment by what you find.
- **Look once for lost images if you keep them in an object store.** Up to v6.0.0-rc19
  the erasure of an EHR or a party could delete an image that a commit for another
  patient was reusing at the same moment. That document was stored without its image,
  and nobody was told. You can be hit if `[record.multimedia]` was on, you erased a
  record, and the same image is in more than one record. Run
  `ferroehr db sweep-blobs` once after the upgrade: it counts them, `--list` names them in
  a file, and the book says [what to do](beyond-core/s3-multimedia.md#find-versions-whose-blob-is-gone).
  From the release after v6.0.0-rc19 on, such a commit is refused with `503` and stored
  when it is sent again. The clinical migration `0040` and the party migration `0037`
  bring one small table each. In a rolling upgrade, erase no EHR and delete no party until the
  last old replica has stopped, and stop every scheduled `sweep-blobs --apply` until it
  runs the new image: an old one still deletes without looking.
- **The change feed's outbox loses an index after v6.0.0-rc19.** The clinical migration
  `0041` and the party migration `0038` drop the index on the commit time, which takes a
  moment once the commits under way have ended. In a rolling upgrade a replica on
  v6.0.0-rc19 or earlier then reads the whole outbox each time it looks for events past
  their retention, by default once an hour, and each time a legal mark is lifted there.
  Where the feed keeps many events, the look for old ones can run into the
  `statement_timeout`: it then removes nothing, logs a warning and tries again the next
  hour. A replica on the new release removes the same events meanwhile. Nothing is lost
  and no commit waits. Lift marks on a replica of the new release: on an old one the lift
  can run into the same limit, it then fails, and the mark stays.
- **A start waits for the commits to parties under way after v6.0.0-rc20.** The party
  migration `0040` changes how the store notes a new login key, and removes the notes
  that held a login. It starts once the commits to parties under way have ended. New
  commits to parties wait until it is done, and reads go on. When another transaction,
  such as one of the identity feed, holds the next table it needs, it steps back at once
  and tries again as described above.
- **The server reports ITS-REST `1.2.0` after v6.0.0-rc19.** `OPTIONS /`, the
  status, the OpenAPI document and `_schema_version` of a query's result said
  `1.1.0`. It is the development text, which openEHR has not released; no request
  is answered differently. Change a client that compares the value with `1.1.0`.
- **The latest version can be a branch from v6.0.0-rc18 on.** A composition, an
  `EHR_STATUS` or a directory that was received from another system and changed
  here is read as changed. The clinical migration `0028` and the party migration
  `0030` build one index over the versions each. Commits wait until it is built
  and reads go on. Expect a few seconds per million versions on local disks, and
  up to half a minute on slow ones: the build reads the version table once and
  sorts 24 bytes a row. This is an estimate, not a measurement. The first start
  then moves each object that has a branch to its latest version, 200 in one
  transaction, and logs how many moved. An object without a branch is not touched.
  In a rolling upgrade, restart one replica once the last old one has stopped,
  since an old replica still writes the head of the trunk.
- **With a journal of withdrawals, the way back to v6.0.0-rc21 ends with the first line.** The
  release after it writes the files of [the
  journal](database-operations.md#with-a-journal-of-withdrawals) under new names, and reads the
  old ones as well. An installation without `[recovery]` is not affected.

  Once the new release wrote one line, v6.0.0-rc21 does not start on that journal, and does not
  replay it: it says that a sealed part is gone. A replay needs the new release or a later one.

  **Run no replica of v6.0.0-rc21 beside the new release**, so stop the old ones before the
  first new one starts. An old replica that replaces a line of the new release leaves the sealed
  content of that line in the directory, also after an erasure, until `keep_days` has passed.
  The lines v6.0.0-rc21 wrote keep their size, which can tell an erasure, until they are replaced
  or go.
- **An index over the times of the day is built, and commits go on meanwhile.** The release
  after v6.0.0-rc20 brings it, with the clinical migration `0043` and the party migration
  `0043`. Each reads the node table twice, the largest table of a store, and indexes the
  `DV_TIME` values alone. No read and no commit waits for it.

  A server answers once its migrations have run, so with one server the time of the build is
  added to its start. In a rolling upgrade the replicas on the earlier release go on.

  The build waits for the transactions that were open when it began. A transaction that stays
  open for five minutes, such as a running `pg_dump`, ends the start with exit status `75`.
  What the build had made is dropped at the next start, which builds it again. Let backups
  end first.

  A `statement_timeout` set on the migrator role or its database also ends the build when it is
  shorter than the build takes, and then every start begins it again and ends the same way. Set
  none there while the index is built.

  **Start no replica of v6.0.0-rc20 or earlier while the index is built**, and let nothing
  restart one: those that already serve are no trouble, but one that starts waits for its
  turn in a way that ends the build in a deadlock just before it is done. The server then
  builds the index again, and gives up with exit status `75` when a deadlock still ends it
  more than five minutes after the first. If that happens, stop the earlier replica, which
  could not start on the newer store anyway, and start the new release again. In Kubernetes,
  keep the old pods as they are and give the startup probe of the new one the time of the
  build.

  Over two million versions, 12 million rows or 2.9 GB of the node table, the build took 2.0 to
  2.4 seconds with the store in memory. A store that does not fit in memory is read from its
  disk twice, which was not measured. As an estimate, take twice the size of
  `clinical.node_hot` over the read speed of the disk. For that time `VACUUM` removes no row
  version that became dead after the build began. Time the start on a restored copy.

  After that a commit writes one index entry for each `DV_TIME` it holds, 60 to 110 bytes of
  write-ahead log in a measurement, and none for any other value.
- **The first start of v6.0.0-rc18 fills the archetype of loaded records.** An
  archive load of an earlier candidate left it out of the row that names the
  latest version, and an access rule on an archetype, or on a category that is
  mapped by archetype, did not apply to those records. The clinical
  migration `0029` and the party migration `0031` look once whether a store holds such
  records, and commits go on meanwhile. The start then fills them, 200 in one
  transaction, and logs how many. A start that stops part way goes on at the next
  one. In a rolling upgrade, load no archive through an old replica once the first
  new one has started: no later start looks for those records.
- **A change type and a lifecycle state keep every attribute from the release after
  v6.0.0-rc19 on.** The `language`, `encoding`, `formatting`, `hyperlink`, `mappings` and
  `preferred_term` a sender states beside the code and the text are served as they were
  sent. They were dropped, and a commit with `mappings` was refused. An attribute that
  breaks its own rule, such as a `language` that is none, is now a `422`, and so is a
  control character in any of them. A terminology id that names a release, such as
  `openehr(3.1.0)`, is kept too: a query on `.../defining_code/terminology_id/value`
  answers it, where it always answered `openehr`. For the versions already stored they are gone.
  The clinical migration `0039` and the party migration `0036` add an empty column to the
  versions and an empty table beside the commit audits each, and rewrite no row. Move all
  replicas together: an older one serves such a version without the attributes, and with
  signing on it cannot verify it. Once the first new one has started, erase nothing and
  load no archive through an older one: an erasure there leaves the row with those
  attributes behind, and a load there drops them.
- **The text beside a change type and a lifecycle state is kept from the release
  after v6.0.0-rc18 on.** A commit that said "aanmaak" beside `249` was answered
  with "creation". New commits are served as they were sent. For the versions
  already stored the text is gone, so they keep the English word. The clinical
  migration `0033` and the party migration `0033` add an empty column to the
  versions and to the commit audits each, and rewrite no row. They hold back reads
  and commits for a moment.

  Look through your AQL, stored queries included, for a condition on
  `change_type/value` or `lifecycle_state/value`. It compares what the sender
  wrote: `= 'creation'` misses an "aanmaak", and `!= 'deleted'` lets a
  "verwijderd" through. Compare the `defining_code/code_string` instead, `249` for
  a creation and `523` for a deletion ([VERSION paths](querying-aql.md#version-paths)).

  Move all replicas together. One of v6.0.0-rc18 keeps the code alone and serves
  the English word for a new commit too. With signing on it refuses to read a
  signed version that carries another text, since the signature covers that text.
- **`DISTINCT` over an object compares all it holds, from the release after v6.0.0-rc19
  on.** This is about an object below a version, such as an `OBSERVATION o` or `o/data`;
  a whole composition answers as before.
  `COUNT(DISTINCT o)` gives a higher number where two objects differ only further down.
  `SELECT DISTINCT o` gives one row for each value and no longer one for each place, so
  there are fewer rows and a stored `OFFSET` points at another one. Both now read all
  that the objects hold and take longer, most of all `COUNT(DISTINCT o)` and
  `SELECT DISTINCT o` over every record; a page with a `LIMIT` and no `ORDER BY` stops
  reading once it is full. Name the EHR or narrow the query where one over every record
  comes past the query time limit. To get a row for
  each place, leave out `DISTINCT` or select `c/uid/value` beside `o`; to count places,
  use `COUNT(o)`.
- **An export names what it includes, or nothing.** `POST {base}/message/export` answers
  `400` to an empty `item_list`, and to empty `criteria` where the entity has no
  `item_list`. Leave both out to export the whole record.
- **A production server names where its withdrawals are kept, from the release after
  v6.0.0-rc19 on.** With `deployment.profile = "production"` and no `[recovery]` table the
  server does not start, and its refusal names `withdrawals_not_kept`. Set up the
  [journal of withdrawals](database-operations.md#with-a-journal-of-withdrawals) on another
  disk, or add `withdrawals_not_kept` to `deployment.accepts` to run as before. `ferroehr
  config check` of the new release reads the table before you switch. The clinical migration
  `0037` and the party migration `0034` add empty tables, some triggers and a column with a
  constant, drop an index of the party store that nothing reads, and rewrite no row.
  They hold back commits for a moment, and reads go on.

  Set `[recovery]` in an update of its own, after the last server of the old release is gone:
  an old one leaves no note of an ended access. The database holds records already, so the
  server asks for a word before it starts: `ferroehr recovery accept-gap --apply --operator
  NAME`. For a backup from before that moment the journal says from when to when it knows
  nothing, so make a new backup right after it. From then on the database knows that a
  journal is kept, and the server does not start without `[recovery]`.

  The Helm overlay `values-production.yaml` does not decide this for you: the chart renders under
  `production` once your values name `recovery.journalExistingClaim`, or `withdrawals_not_kept`
  in `config.deployment.accepts`.
- **Give an application that queries a scope to read compositions, before v6.0.0-rc21.**
  A query of which the caller's scopes can admit no row answered `200` with no rows, which
  reads as "this patient has no documents". It answers `403` now, a stored query and a cohort
  that have run for a long time included. Look at each client, user and person that holds an
  `aql-` scope:
  - one that queries compositions, or anything inside them, needs `composition-<template>`
    with `r` for the templates it reads, in the same compartment: `patient/`, `user/` or
    `system/`.
  - one that queries the EHR's own data (`EHR` alone, `EHR_STATUS`, `FOLDER` or
    `EHR_ACCESS`), one with a path below `e/ehr_status`, and one that joins a party to its
    EHR (`FROM PERSON p CONTAINS EHR e`) needs `composition-*` with `r`.
  - one that finds a patient's compositions by number, `WHERE
    e/ehr_status/subject/external_ref/id/value = `, needs `composition-*` with `r`
    too, for that path. An application with scopes on some templates asks `GET
    /ehr?subject_id=…&subject_namespace=…` for the EHR, under a credential that may, and
    queries that `ehr_id`.
  - one that reads the [access log](access-log.md#reading-the-access-log-over-its-rest) alone needs nothing more.

  A cohort query that is no AQL the server runs answers `400` also when its cohort is empty,
  which answered `200` before.

  With a token, give the scope at the authorization server. With HTTP Basic, give it in the
  `hold_scopes` grant of the caller's `PERSON`
  ([Operational policy](operational-policy.md#what-the-grants-decide)). A caller that holds
  `composition-*` with `r` notices nothing.
- **Some writes and queries that were taken are refused after v6.0.0-rc19.** Nothing stored
  changes: every version reads, exports and imports as before. Check what your
  applications send:
  - a member of a CONTRIBUTION that updates a COMPOSITION and holds the `uid` of another
    one. Send the `uid` you read, or none.
  - a `change_type` or `lifecycle_state` with an empty text, and a `change_type` code
    with spaces around it. Send the code and its text.
  - an attestation whose `reason` or `description` is empty, whose coded `reason` is not
    of the openEHR terminology, or whose `attested_view` or `items` breaks the rules of
    its class. The answer names the rule: correct that part, or leave `description`,
    `attested_view` or `items` out.
  - an empty `description` in a commit audit. Leave it out.
  - an empty `openehr-ehr-id` header, or `ehr_id` as a member of a query body. Give the
    id in the header or as the query parameter. An `ehr_id` (or `$ehr_id`) in
    `query_parameters` that the query does not read as `$ehr_id` is refused as well: send it
    as the query parameter `ehr_id` or in the header. So is a cohort query that names one EHR.
  - two `openehr-template-id` headers that name different templates, the older
    `openEHR-TEMPLATE_ID` included.
  - a `query_type` with a version that is no version, such as `AQL::`. Send `AQL` or `AQL::1`.
  - a URL parameter that is not percent-encoded UTF-8, or that has a value and no name.
  - an AQL comparison of a date-time with a day or an hour that does not exist, such as
    `'2026-02-30'` or `'2026-06-01T24:30'`. It kept no row before. Send a day and a time that exist.
  - a query parameter given twice in one body, as `x` and as `$x`. Send it once.

  One answer changes with no refusal: `SUBSTRING` with a position below 1, and `SUBSTRING`
  or `ROUND` with a fraction where AQL takes an Integer, answer `null`. Send an Integer, and
  a position from 1.
- **The way back over the view of the policy revisions.** The clinical migration `0036`
  adds the view `clinical_door.policy_revisions` and changes no row. To go back to the
  release before, restore the backup you took before the upgrade. Where `0036` is the only
  migration that ran since, this undoes it instead: `DROP VIEW
  clinical_door.policy_revisions`, and `DELETE FROM clinical._sqlx_migrations WHERE
  version = 36`.
- **A bulk delete names its EHRs, or none.** `DELETE {base}/admin/ehr/all` answers `400`
  to a blank entry in `ehr_id`, a trailing comma included, and to any other query
  parameter. Leave `ehr_id` out to delete every EHR.
- **With `spec_profile = "stable"`, stop every replica of v6.0.0-rc19 or earlier
  before the first new one starts.** An old replica marks each version it writes as
  released content without looking, and the new release trusts a mark made after the
  upgrade. The clinical migration `0038` says which marks were made before it. It
  locks the version table for a moment and rewrites no row, but it waits for the
  transactions that run, and reads and writes wait behind it for as long. Under
  `stable`, a version stored before the upgrade is judged each time it is read, which
  costs one more parse. Under `development`, the default, a rolling upgrade is safe
  and nothing changes.
- **Take `legal_purposes` out of `[authz.party_binding.patient]`.** The key said
  which of a person's names `GET {extensions}/ehr/{ehr_id}/subject` showed, and both
  are gone. The books of v6.0.0-rc17 and v6.0.0-rc18 printed the whole section, so a
  site that copied it has the key. The server then does not start and names it as an unknown field:
  delete the line, there is nothing to put in its place. `name`, `birth_date` and
  `sex` of the same section stay. `ferroehr config check` of the new release finds the
  key before you switch.
- **The access settings are written with a CONTRIBUTION from v6.0.0-rc21 on.** In place of `PUT
  {extensions}/ehr/{ehr_id}/ehr_access`, send `POST /ehr/{ehr_id}/contribution`
  with one `EHR_ACCESS` version whose `preceding_version_uid` is the current
  version; its answer carries the `covers-nothing` header. In place of `GET
  {extensions}/ehr/{ehr_id}/ehr_access/{version_uid}`, ask `SELECT a FROM EHR e
  CONTAINS VERSION v[ALL_VERSIONS] CONTAINS EHR_ACCESS a WHERE e/ehr_id/value =
  $ehr_id AND v/uid/value = $version_uid`. **Look at four things in your application:**
  - **The write needs one more scope.** The `PUT` asked for `composition-*.u`, the
    CONTRIBUTION asks for `composition-*.c` beside it. An app with `patient/composition-*.ru` can
    no longer withdraw a consent until its grant holds `c`. The query needs
    `aql-*.s`.
  - **The query does not answer a patient's own app in every case.** It names the EHR in
    the `ehr_id` parameter of the request too, else a patient or a representative gets
    `403`. Without that parameter it gives no row for an EHR that is not queryable, to
    anyone. With it or without it, it gives no row to anyone but the controller while the
    current settings hold an exclusion the controller made. The removed `GET` gave the
    version without the exclusion.
  - **An earlier version by its time works in those cases, with the
    `composition-*.r` of the removed `GET`.** Read `GET
    {extensions}/ehr/{ehr_id}/versioned_ehr_access/revision_history`, take the
    `time_committed` of the version, and send `GET
    {extensions}/ehr/{ehr_id}/ehr_access?version_at_time=<time_committed>`. The answer
    leaves the exclusions out, and its `uid` says which version it is.
  - **The answer of the write is that of a CONTRIBUTION.** Its `ETag` names the
    CONTRIBUTION and not the new version, and a `412` carries no `ETag` of the current
    version. Read the next `preceding_version_uid` from `GET
    {extensions}/ehr/{ehr_id}/ehr_access`. The body states the committer, which the `PUT`
    filled in.
- **No check runs before the import of an EHR Extract from v6.0.0-rc21 on.** `POST
  {extensions}/message/import-check` is gone. Ask first whether the CDR holds the EHR
  (`GET /ehr/{ehr_id}`), an EHR of its subject (`GET /ehr` with `subject_id` and
  `subject_namespace`) and the templates the compositions name (`GET
  /definition/template/adl1.4` and `/adl2`). **Three things an application no longer
  learns before the import:**
  - whether each composition passes its template, and what is wrong with one that does
    not. The import stores it all the same. Its `ferroehr-notices` header counts these
    versions, and [each version lists its own
    findings](beyond-core/messaging.md#importing-and-cloning-across-systems).
  - whether a code of a value set that only your terminology server knows is a right
    one. The import does not ask that server, so nobody judges such a code any more: it
    is counted as `not-checked`.
  - whether the import would be refused for another reason. It says so when it runs, and
    then stores nothing.
- **No operation lists archetypes or answers their source from v6.0.0-rc21 on.** An
  application reads templates, with `GET /definition/template/adl1.4` and `/adl2`, and a
  template names the archetypes it uses. `ferroehr definitions load` stores an ADL 2
  archetype, and so does `POST /definition/template/adl2`; `GET
  /definition/template/adl2/{archetype_id}` with `Accept: text/plain` answers its source.
  ITS-REST describes these two for templates, so do not count on them with another CDR.
  `POST {extensions}/definition/archetype/adl1.4` and the conversion to ADL 2 stay, and
  nothing answers a stored ADL 1.4 source: the first item of this page says what to save.
- **A system that feeds practitioners and their roles needs the right to.** A `ROLE` whose
  `name` is a code says which role its performer holds in the access policy. Its writer is
  a SCIM client with a `scim_provision` grant that lists the role
  ([SCIM roles](installation/config-scim.md#roles)), or a caller holding `admin_role`.
  With `access_demographic` or the product scope alone the answer is `403`, whether the
  `ROLE` is created, changed or deleted. Such a system still writes persons and roles
  named in text. Before you upgrade, move a feed of coded roles to SCIM. `admin_role`
  would do as well, but it gives far more than a feed needs.
- **A feed of organisations meets `403` in four cases,** unless its login holds
  `admin_role`. This is about FerroBRIDGE too, where it writes FHIR `Organization`s to
  the demographic store. The feed registers organisations and keeps their names and
  addresses current as before. An administrator does the following:
  - register an `ORGANISATION` under an identifier another one is found by. That is the
    first `DV_IDENTIFIER` in `details` that is no client identifier;
  - change the coded type of a stored `ORGANISATION`, or add, change or remove one of its
    identifiers, or put another one first. The order of those behind the first is no
    change;
  - delete an `ORGANISATION` with a coded type or an identifier;
  - bring such a one back after it was deleted.
- **A care relationship names a provider that one `ORGANISATION` is.** When two in your
  store are found by its identifier, a new or changed care relationship is refused with
  `422` at `/details`. Those that are stored go on, and an archive that holds them
  loads. Look for such pairs before you
  upgrade, with the second query below, and leave the identifier with one of them.
- **Look once at who wrote the coded roles and the organisations.** Run both queries as an
  administrator, since other callers do not see every party. They answer a row for each
  version with who committed it. Expected
  committers are your administrators and SCIM clients, and for organisations your feed.
  Look at the rows of anybody else, and delete what nobody assigned. Nothing that is
  stored changes by the upgrade.

  ```sql
  SELECT r/uid/value, r/name/value, r/performer/id/value,
         v/commit_audit/committer, v/commit_audit/time_committed/value
  FROM VERSION v[ALL_VERSIONS] CONTAINS ROLE r
  WHERE EXISTS r/name/defining_code/code_string
  ```

  ```sql
  SELECT o/uid/value, o/name/value, o/details,
         v/commit_audit/committer, v/commit_audit/time_committed/value
  FROM VERSION v[ALL_VERSIONS] CONTAINS ORGANISATION o
  ```
- **Two endpoints of the extensions are gone.** An application that calls `GET
  {extensions}/ehr/{ehr_id}/subject` reads the `EHR_STATUS` and asks AQL for the
  `PERSON` ([whom the record is
  about](using-the-api/resources.md#whom-the-record-is-about)). One that calls `GET
  {extensions}/admin/access-log` asks AQL for the entries
  ([reading the access log](access-log.md#reading-the-access-log-over-its-rest)).
- **A lift of a restriction or an objection brings its commits back into the change
  feed.** That holds for a mark set before the upgrade too. A mark that was lifted
  before it stays missed: a reader that read the record while such a mark stood
  [reads the record once more](beyond-core/outbox-feed.md#when-events-are-gone). In a
  rolling upgrade, lift no mark through an old replica.
- **An audit record from before the upgrade is not found by its request id where it
  did not name one.** The `AuditEvent` of a read of a party or of an administrative
  operation now shows its request (`XrequestId`), for the records already stored too.
  A search by `entity.identifier` with that id finds the ones written since. Every
  search that found an older record still finds it.
- **Every start names the template of the compositions whose rows name none.** The
  import of an earlier candidate leaves that name out. The clinical migration `0034`
  makes a list of such compositions, which the database keeps from then on. It holds
  commits back for a moment. The migration `0035` puts the stored ones on the list:
  it reads the versions once, and commits and reads go on beside it. A start then
  fills the listed compositions before it serves a request, 200 in one transaction,
  and logs how many versions it filled. A start that stops part way is gone on with
  by the next one. In a rolling upgrade, an old replica's import is listed too:
  restart one replica once the last old one has stopped, and it is filled.
- **A look-up by subject is judged like a read of the record.** `GET /ehr?subject_id=`
  answers `403` with a `refusal` code to a caller who is refused that record by its
  `ehr_id`. An application that looks a patient up in an emergency, or on another justified
  ground, sends the purpose of use (`x-purpose-of-use`) and the reason (`x-access-reason`)
  with the look-up itself. On `refused-reason-missing`, `refused-purpose-missing` or
  `refused-no-care-relationship` it asks for them and looks up again. A `403` says that there
  is a record, so create none.
  FerroSMART's patient picker looks patients up by subject: upgrade FerroSMART first, to a
  release after 0.28.2, so that the picker tells a user who may not open the record. The picker
  sends a purpose of use and no reason, so a launch on an emergency or another justified ground
  ends in `refused-reason-missing` there. Such a launch names the patient without the picker.
- **An export by subject finds what a look-up by subject finds.** `POST /message/export`
  with a `subject_id` answers `404` to a caller who may not find that EHR with
  `GET /ehr?subject_id=`. An application that exported by subject what its user may
  read of such a record names the EHR by its `ehr_id` instead.
- **A client that changes or deletes through a CONTRIBUTION asks for `u` and `d`.**
  `POST /ehr/{ehr_id}/contribution` asks a token for `c` on every template, as before,
  and now also for what each member does: `u` for a modification and an attestation, `d`
  for a deletion, on the template of a COMPOSITION, and on `composition-*` for an
  `EHR_STATUS`, a `FOLDER` and the `EHR_ACCESS`. A client with `composition-*.c` alone
  gets `403` and the `insufficient_scope` challenge for such a set, and nothing of the set
  is stored. Let your authorization server give the scopes before you upgrade. A client
  that holds `composition-*.cud`, and one that only creates, need nothing new.
- **A person who sets who may see their record needs `u`.** Their settings
  (`EHR_ACCESS`) are a modification in a CONTRIBUTION, so the token of their app needs
  `patient/composition-*.u` beside `c`. Add it where your authorization server lists the
  scopes of a patient and of their app; the FerroSMART files of the quickstart have it.
  The `u` opens nothing a professional inserted: a person still changes only what they
  inserted themself.
- **What the other products of the family need.** None of them sends an extract or an
  ADL 1.4 archetype.

  | Product and lane | What it sends | Scopes on `composition-*` |
  |---|---|---|
  | FerroBRIDGE: results and visits over HL7 v2 | creations, modifications and deletions in a CONTRIBUTION | `crud`, as its book says |
  | FerroBRIDGE: documents over HL7 v2 | creations and modifications | `cru`, as its book says |
  | FerroBRIDGE: patients and vaccinations over HL7 v2 | creations | `cr`, as its book says |
  | FerroBRIDGE: FHIR in | creations, and modifications for an update | `cr`, and `u` for an update, as its book says |
  | FerroBRIDGE: moving a composition after an undone merge | a creation, a deletion, and a modification of the copy when the original changed meanwhile | **`crud`**: add `u` to the `crd` its book names |
  | FerroBRIDGE: consent (`[facade.consent]`) | a modification of the settings, with the token exchanged for the person who asks | **`cru`** on the token of that person: `patient/` for the patient, `user/` for a gate-keeper |
  | FerroTASK | a CONTRIBUTION of creations alone | nothing new |
  | FerroFED | the caller's CONTRIBUTION, with the caller's own scopes | nothing for FerroFED; the caller needs `u` and `d` as at FerroEHR itself |
  | FerroPIX | nothing on these routes | nothing new |
- **An import into an EHR asks for what it does there.** `POST /message/import/{ehr_id}`
  asks a token for `c` on every template, as before, and now for `u` where the extract
  adds a version to an object the EHR holds and for `d` where that version is a
  deletion, as a CONTRIBUTION does. A token that lacks one gets `403`, and nothing of
  the extract is stored. A clone into a new EHR asks for `c` alone.
- **The parties of an extract ask for the permission of the DEMOGRAPHIC API.** That is
  the `access_demographic` grant of a client or the `[auth] product_scope`. An import of
  an extract that carries parties answers `403` without it. An export goes on without it,
  and gives a content item with `is_masked` true in place of each party. Give a client
  that moves whole records between systems the grant before you upgrade. A person who
  exports their own record gets their own `PERSON` whole, and the others masked.
- **An import writes no party its caller could not write.** A party that this server
  does not hold yet is judged as on its own route. These are an administrator's: a party
  with a login key, a professional `ROLE`, a care team, an `AGENT` with a client
  identifier and a `ROLE` that grants an operation. A `PERSON` that names the records it
  is the subject of (`record_subject`) needs the `write_care_relationship` grant. One
  refused party refuses the whole import. **That is nearly every
  record written by professionals who log in,** since the `composer` names their `PERSON`.
  Three ways to move such a record:
  - an administrator who holds the import grant as well imports the extract. The role
    alone opens no import;
  - a client without `access_demographic` exports it. The parties are masked, so the
    import carries none;
  - `ferroehr load` stores a whole archive of the source, its parties with their ids and
    its EHRs.

  A party you create anew gets an id of its own, so it does not stand in for the one in
  the extract. An export masks an `AGENT` with a client identifier and a
  `ROLE` that grants for everybody but an administrator.
- **An import into an EHR that exists meets what a commit into it meets.** Nothing of the
  extract is stored otherwise. A clone into a new EHR is as before.
  - **Restriction of processing** (GDPR Art. 18): `403` for an EHR or an object that is
    restricted, also for an administrator. Lift it first.
  - **`is_modifiable` is false:** `409` for content, unless the extract brings an
    `EHR_STATUS` that makes the EHR modifiable again. The `EHR_STATUS` alone lands. For a
    late extract into a closed EHR, such as that of somebody who died, set `is_modifiable`
    to true on the `EHR_STATUS` here, import, and set it back.
  - **The settings of the EHR and the rules of your access policy** judge each version, by
    the template, archetype, origin and episode it states itself. The `403` names the
    refusal as it does for a commit. A version of an object the caller may not see answers
    `404`. An extract of parties alone is judged by the EHR, so it gets `403` where
    the EHR admits the caller for some templates only.

  This can stop a client that brings a second extract into an EHR it cloned before:

  | The refusal | Why | The way out |
  |---|---|---|
  | `refused-sensitivity`, `refused-confidentiality` | the policy classifies a template of the extract | a `permit` rule whose `applies_to` names the `AGENT` of the client by `party` and whose `data` names the sensitivity or the level ([Controller rules](access-policy.md#controller-rules)) |
  | `refused-policy-denied` | a `deny` rule covers the client | a `permit` in the `exceptions` of that rule that names the `AGENT` |
  | `refused-consent-required` | the default of the EHR, or of the server, is `restricted` or `consent_required` | a `permit` directive in the settings of that EHR. **A rule of the policy does not lift this one** |
  | `refused-consent-denied` | a directive of the person | the person, or who keeps their settings |

  A server whose default is `open`, as shipped, and that has no such rule changes nothing.

- **An upload that replaces an ADL 1.4 archetype asks for `u`.** A token with
  `template-*.c` stores a new archetype and gets `403` for one whose id is stored
  already. A script that loads its archetypes again at each start needs `template-*.cu`.
- **Run `ferroehr db sweep-blobs --apply` once after the upgrade where you offload
  multimedia and undid a merge of two patients.** The upgrade erases what a deleted EHR
  left of a document that had been moved into it, in the record the document came from.
  It takes the references to its images and cannot reach the bucket: the
  [sweep](beyond-core/s3-multimedia.md#blobs-nothing-references) deletes the images no
  version references.
  In a rolling upgrade, a replica on v6.0.0-rc20 that erases an EHR empties such a document
  too and leaves its images: run the sweep once the last old replica has stopped. One on
  v6.0.0-rc19 or earlier leaves the content, so erase no EHR through it. If one was, run
  this as the owner of the clinical database once the last old replica has stopped, and the
  sweep after it. It changes nothing where no such document is left:

  ```sql
  UPDATE clinical.undone_merge_decision u SET decision = 'leave', to_ehr_id = NULL, moved_to = NULL
   WHERE u.decision = 'move' AND u.done_at IS NOT NULL
     AND NOT EXISTS (SELECT FROM clinical.ehr e WHERE e.id = u.to_ehr_id);
  ```

  Until it stops, an old replica also stores a committer that a sender states in the shared
  table:
  [look there](operations-admin-apis.md#physical-deletion) after the next erasure.
- **The erasure of an EHR no longer reads the archive of all others.** The clinical migrations
  `0045`, `0046` and `0047` build an index each on the cold tier. They are built as the index
  over the times of the day is, and what is said there of open transactions, a
  `statement_timeout` and replicas that start holds for them too. Commits, archiving and
  erasing go on meanwhile. A store without archived records builds them at once. As an
  estimate, not a measurement, expect a few seconds per million archived versions and index
  on local disks, so some 20 to 60 minutes for 100 million, which one server adds to its
  start. The three take about 40 bytes for each archived version and as much for each
  attestation, computed as some 4 GB for 100 million versions.
- **The erasure of a party no longer reads the parties of all others.** The party migrations
  `0058` to `0063` do this on a store that exists: `0058` and `0059` index its archived versions
  by `CONTRIBUTION` and by commit audit, `0060` its archived attestations by `CONTRIBUTION`.
  `0061` adds a function that reads the ids a stored body names, and touches no row. `0062`
  (live) and `0063` (archived) index the stored parties and relationships by those ids. No
  stored row changes. The five indexes are built as the three for an EHR above are, and what is
  said there of open transactions, a `statement_timeout` and replicas that start holds for them
  too: commits, archiving and erasing go on meanwhile. A build that is cut off is dropped and
  done again at the next start. On a CI runner, a store with 40,000 versions, 8,000 of them
  relationships and half of all archived, took
  ([run 53314707561](https://github.com/FerroHEALTH/FerroEHR/actions/runs/53314707561)):

  | Migration | PostgreSQL 19 | PostgreSQL 18 | Size of the index |
  |---|---|---|---|
  | `0058`, 20,020 archived versions | 20 ms | 21 ms | 632 KiB |
  | `0059`, 20,020 archived versions | 28 ms | 26 ms | 632 KiB |
  | `0060`, 4,000 archived attestations | 8 ms | 4 ms | 144 KiB |
  | `0062`, 4,001 live relationships | 114 ms | 116 ms | 576 KiB |
  | `0063`, 4,040 archived relationships | 115 ms | 114 ms | 576 KiB |

  Commits written beside each build took at most 8 ms there. A larger store was not measured.
- **An erasure reads the change feed's outbox once.** It read it once for each `CONTRIBUTION` of
  the EHR. The clinical migration `0048` and the party migration `0044` put a trigger in the
  place of a foreign key. They read no row, and commits and the readings of the feed and of
  `CONTRIBUTION`s wait for that moment. A replica on an earlier release that erases an EHR
  meanwhile takes its events too. **Lift no restriction or hold through a replica of
  v6.0.0-rc20 or earlier while an EHR is erased:** it can write events of commits that are
  gone, and the feed then serves them.
- **Run no `pg_dump` while the server upgrades.** A dump holds a lock on every table
  until it ends, so a migration that alters one does not get its lock, and after five
  minutes the start ends with `75`. The clinical migrations `0020` and `0028` and the
  party migration `0030` first build an index, which a dump lets through and commits wait
  for, and are refused at their last step: the build is lost and is done again after the
  dump. Take the backup first and let it end. Pause the chart's backup CronJobs
  (`backup.enabled`) or upgrade outside their hours, then start the new release.
- **A long first start needs no longer startup probe.** `/health/liveness` answers
  `200` from the start of the boot, and `/health/readiness` answers `503` until the
  migrations and the steps above are done.
- **The chart's production overlay asks for a new Secret per cluster from
  v6.0.0-rc17 on.** The serving pod checks the schema on a login of its own, so that it
  no longer holds the migrator's. Before you upgrade with `values-production.yaml`,
  make the role and a login on each PostgreSQL cluster, and put its DSN in the Secrets
  `ferroehr-db-verify`, `ferroehr-db-party-verify` and `ferroehr-db-audit-verify`:

  ```sql
  CREATE ROLE ferroehr_verifier NOLOGIN NOINHERIT;
  CREATE ROLE a_verifier LOGIN PASSWORD '…' IN ROLE ferroehr_verifier;
  ```

  The migration Job of the upgrade gives the role its reads before the new pods start.
  Your own values file without `verifyExistingSecret` works as before.
- **The chart asks for four database logins from 45.0.0-rc19 on.** A values file with one
  Secret is refused, and the message names what is missing. Make the logins with
  `separate-logins.sql` of the release, which hands your store over to them, and name
  their Secrets ([Move a store that ran on one
  login](installation/kubernetes.md#move-a-store-that-ran-on-one-login)):

  | Value | Login |
  |---|---|
  | `database.existingSecret` | `ferroehr_clinical` |
  | `database.party.existingSecret` | `ferroehr_party` |
  | `database.verifyExistingSecret` | `ferroehr_verifier` |
  | `migrations.job.existingSecret` | `ferroehr_migrator` |

  Take `runByMigratorRole` out from under `migrations`: it is gone. Upgrade with your values file
  (`-f`), because `--reuse-values` brings the defaults of the old chart along. A trial
  without patient data stays on one login with `database.singleCredential: true`. An
  installation on `values-production.yaml` names all of them already and changes nothing.
- **An installation with Docker Compose has a file for real data.**
  `docker-compose.yml` stays the quickstart, on one login with known passwords. If you keep
  patient data in it, move the store to `docker-compose.production.yml`
  ([Move a store of the
  quickstart](installation/compose-production.md#move-a-store-of-the-quickstart)).
- **With the patient identity feed (`[pix]`), look for two patients on one `PERSON` before
  you upgrade.** A candidate up to 6.0.0-rc18 could tie a patient without a `PERSON` to another
  patient's, whose record their identifier then opened. This release
  closes such a `PERSON` to every identifier it carries, **the right one too**: from then
  on a contact point and an agreement of `attested_care` find no record by either
  patient's identifier, and the `pmir_refused_messages` indicator reads `DEGRADED`, until you have put
  the `PERSON` right. The record is still reached by its EHR id and through care
  relationships.
  1. Before the upgrade, run the statement of
     [One `PERSON` is of one patient](installation/config-integrations.md#pix). It only
     reads. No row means nobody is tied so now. For each row, tell those who find the
     patient by a number how they reach the record meanwhile.
  2. Upgrade. Once the last replica of the earlier release has stopped, run the statement
     again, because one still running can tie a patient. A `PERSON` it tied is closed
     within five minutes.
  3. For each row take the steps there. They also say how to see who opened the record.

  The statement does not find a patient the
  Registry has deleted since, nor a record a merge took along that is undone
  by now. For those look at each undone merge:

  ```sql
  SELECT merged_pix, survivor_pix, merged_person, survivor_person
    FROM party.pmir_merge WHERE reverted_by IS NOT NULL;
  ```
- **With `[pix]`, FerroEHR now searches at the Registry.** The first message about a patient
  finds their `PERSON` by an identifier. When that `PERSON` carries another identifier the
  Registry does not give them, FerroEHR asks whose it is before it ties the two. An old
  number nobody has changes nothing for you. One of another patient refuses the message
  as `ambiguous` and closes the `PERSON` to every identifier, the right one too, until
  you have corrected it.
  - Before the upgrade, check that the client of `[pix.endpoint]` may search patients
    (`system/Patient.rs`) and that the Registry answers `POST [base]/Patient/_search`.
    Without an answer, the first message that needs one waits, and every one after it.
  - From the receipt of such a message until it is applied, the `PERSON` is found by no
    identifier. That takes moments, or as long as the queue before it takes: run a bulk
    load at a quiet hour. It also lasts while the Registry does not answer.
  - One case nothing can see: a `PERSON` tied to no patient yet, whose own patient the
    Registry knows by no identifier on it. The first patient announced with one of those
    identifiers is then taken for its owner. If you may have such patients, correct the
    identifiers on their `PERSON` or at the Registry before the upgrade.
- **Set `log_error_verbosity = terse` on a PostgreSQL of your own** and reload it, before or
  after the upgrade. Without it PostgreSQL writes the values of a refused key into its own
  log, and one can be a patient's number. The compose files set it.
  Elsewhere FerroEHR warns at start while it is missing. A `csvlog` or `jsonlog` holds the
  values all the same: change `log_destination`, or keep that log as patient data
  ([how](installation/config-server.md#keeping-values-out-of-postgresqls-log)).
- **Pin the image.** Deploy an immutable tag or, better, a `@sha256` digest,
  never `latest`; roll back by re-pinning the prior digest, since the schema's
  backward compatibility makes that safe.
- **Stay available.** Keep at least two replicas (or autoscaling) and a pod
  disruption budget so node drains and upgrades never fully interrupt the
  API. The default 30-second termination grace period covers the server's
  shutdown; the audit records are stored before each response, so a
  replica that stops leaves nothing in memory.

## Compositions that lost content through FLAT

The candidates up to 6.0.0-rc16 could leave content out
of a FLAT or STRUCTURED read without saying so. A client that read such a
document, changed something and wrote it back stored a version without that
content. It happened to:

- what stands under the `other_context` of a composition, when the template gives
  `EVENT_CONTEXT` a node id. Its Web Template then has an `aqlPath` that starts
  with `/context[`;
- what a sender put in an open archetype slot, which the Web Template has no path
  for.

Canonical JSON and XML were not affected. If nobody writes compositions as FLAT
or STRUCTURED, you have nothing to look for.

**Find the versions.** Run the two queries below for each such template, on the
release you run now or after the upgrade. They answer version ids only, no
clinical content. The account needs to read every EHR you want to check. Page
with `fetch` and `offset` until a page comes back short, and save the pages of
the first as `with.json` and of the second as `without.json`.

```sql
SELECT e/ehr_id/value, v/uid/value
FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c
WHERE c/archetype_details/template_id/value = 'your template id'
  AND EXISTS c/context/other_context
ORDER BY v/uid/value
```

```sql
SELECT e/ehr_id/value, v/uid/value
FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c
WHERE c/archetype_details/template_id/value = 'your template id'
  AND NOT EXISTS c/context/other_context
ORDER BY v/uid/value
```

This prints, for each version that lacks the content while the version before it
has it, the EHR, that version and the one before:

```bash
jq -rn --slurpfile with with.json --slurpfile without without.json '
  def rows($held): .rows[] | {ehr: .[0], uid: .[1], held: $held}
    | . + (.uid | split("::") | {object: .[0], tree: .[2]})
    | select(.tree | test("^[0-9]+$"));
  [($with[] | rows(true)), ($without[] | rows(false))]
  | group_by(.object)[] | sort_by(.tree | tonumber)
  | range(1; length) as $i | select(.[$i - 1].held and (.[$i].held | not))
  | [.[$i].ehr, .[$i].uid, .[$i - 1].uid] | @tsv'
```

For an open slot, put the archetype path of the attribute the slot stands under in
the place of `c/context/other_context`. A version whose slot held several nodes
and lost one is not found this way.

**Look at each one.** A person may have removed the content on purpose. The change
history of the composition says who committed the version and when.

**What can be put back.** The version before still holds the content, and no
version is ever changed or removed. Read both versions as canonical JSON, copy the
content from the earlier into the latest one, and commit that as a new version
with `If-Match`.

**What cannot.** Under a template of the first kind, the Web Template offered two
context nodes. When one FLAT or STRUCTURED document filled both, the health care
facility and the participations given on the first were not stored. They stand in
no version and no query finds them; only the system that sent the document can
have them.

### An event that changed its name

A template can give one of two events of a node id no content, for example a
"Follow up" that only names its time beside a "Baseline" with values. The Web
Template then has no node for that event. Up to 6.0.0-rc19, a FLAT or STRUCTURED
read showed a record that holds only the follow-up under the path of the baseline.
What was stored was right, and canonical JSON and XML showed it.

A client that read such a record as FLAT or STRUCTURED, changed something and wrote
it back sent the follow-up as "Baseline". The version before still has the right
name.

After 6.0.0-rc19 the read of such a record is answered with **406**, as the one
of a record with a third event name beside these two is. A client reads canonical
JSON or XML for it.

**Find the versions.** Take the `archetype_node_id` the two events share, from the
template, and run this on the release you run now or after the upgrade. It answers
version ids and the names of the events. Page with `fetch` and `offset` until a page
comes back short, and save the pages as `events.json`.

```sql
SELECT e/ehr_id/value, v/uid/value, n/name/value
FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c CONTAINS EVENT n
WHERE c/archetype_details/template_id/value = 'your template id'
  AND n/archetype_node_id = 'at0002'
ORDER BY v/uid/value
```

This prints, for each version that lacks an event name the version before it has,
the EHR, that version, the one before, the names that went and the names that came:

```bash
jq -rn --slurpfile events events.json '
  [$events[].rows[] | {ehr: .[0], uid: .[1], name: .[2]}
    | . + (.uid | split("::") | {object: .[0], tree: .[2]})
    | select(.tree | test("^[0-9]+$"))]
  | group_by(.object)[]
  | group_by(.tree | tonumber) | map(.[0] + {names: (map(.name) | unique)})
  | range(1; length) as $i | .[$i - 1] as $before | .[$i] as $now
  | ($before.names - $now.names) as $gone | select($gone != [])
  | [$now.ehr, $now.uid, $before.uid, ($gone | join(", ")),
     ($now.names - $before.names | join(", "))] | @tsv'
```

A row where "Follow up" went and "Baseline" came is what to look for. A version that
lost every event of the node id is not found this way. Look at each one, and put the
name back as above.

**An entry or a cluster beside an open slot.** Up to 6.0.0-rc20 the same happened
where a template names an entry or a cluster and has an open slot beside it that
takes the same archetype. A composition with only what fills the slot was shown
under the path of the named one, and one that was written back has the name of the
template. After 6.0.0-rc20 the read is answered with **406**, unless the template
demands the named one: then what stands alone there is still
[taken for it](using-the-api/content-negotiation.md).

To find these versions, run the query with the class in the place of `EVENT`, for
example `OBSERVATION` or `CLUSTER`, and the archetype id in the place of `at0002`.
The `jq` line stays the same. The name the template gives is the one that came.

### Find the values a template no longer admits

From the release after 6.0.0-rc20 the server checks more constraints on a quantity, a
proportion, a count, a date, a time, a duration and a coded text. Run these on the clinical
database before the upgrade. They answer the templates that can hold such a constraint, and
more than those. An ADL 1.4 template that the first does not name changes nothing for you.

<!-- upgrade-query: adl14-templates -->
```sql
SELECT template_id,
       content ~ 'rm_attribute_name>units<' AS units,
       content ~ 'rm_attribute_name>(magnitude|precision|is_integral)<' AS numbers,
       content ~ '"[a-zA-Z0-9:]*C_(DURATION|DATE|TIME|DATE_TIME)"' AS times,
       content ~ '>DV_CODED_TEXT<' AND content ~ '"[a-zA-Z0-9:]*C_STRING"' AS texts
FROM clinical.template_store
WHERE content ~ 'rm_attribute_name>(units|magnitude|precision|is_integral)<'
   OR content ~ '"[a-zA-Z0-9:]*C_(DURATION|DATE|TIME|DATE_TIME)"'
   OR (content ~ '>DV_CODED_TEXT<' AND content ~ '"[a-zA-Z0-9:]*C_STRING"')
ORDER BY template_id;
```

<!-- upgrade-query: adl2-templates -->
```sql
SELECT hrid
FROM clinical.adl2_artefact
WHERE adl ~ 'DV_(QUANTITY|PROPORTION|DATE|TIME|DATE_TIME|DURATION)\['
   OR (adl ~ 'DV_CODED_TEXT\['
       AND adl ~ '[^/]\mvalue\s+(existence\s+\S+\s*\{[^}]*\}\s+)?(matches|is_in|∈)\s*\{\s*["/^]')
ORDER BY hrid;
```

The second query also names archetypes: look at each template that uses one. It does not find
a constraint that a specialised archetype or a template writes with a path in place of the
type, as in `/data[id2]/value[id3]/units matches {"kg"}`.

In each template, look for the `ELEMENT` whose value has such a constraint. Take the template
id and the node id of that `ELEMENT`, and compare what this answers with what the template
allows:

<!-- upgrade-query: values -->
```sql
SELECT e/ehr_id/value, c/uid/value, n/value/magnitude, n/value/units, n/value/precision
FROM EHR e CONTAINS COMPOSITION c CONTAINS ELEMENT n
WHERE c/archetype_details/template_id/value = 'your template id'
  AND n/archetype_node_id = 'at0004'
ORDER BY c/uid/value
```

This one is AQL. For another type of value, select these in place of the last three:

| Value | Select |
|---|---|
| a date, a time, a duration or a coded text | `n/value/value` |
| a proportion | `n/value/numerator, n/value/denominator, n/value/precision` |
| an interval of quantities or counts | `n/value/lower/magnitude, n/value/lower/units, n/value/upper/magnitude, n/value/upper/units` |
| an interval of dates, times or durations | `n/value/lower/value, n/value/upper/value` |

A record that does not meet the template stays readable. Correct it with the next version of
the composition.

### Find the patterns with a zone or a number

From the release after v6.0.0-rc23 the zone and the numbers of a date or time pattern are
checked. Run these on the clinical database before the upgrade. They answer the ADL 1.4
templates, and the ADL 2 templates and archetypes, with such a pattern, and the
ADL 1.4 templates whose `timezone_validity` allows no zone. One that neither names changes
nothing for you.

<!-- upgrade-query: adl14-temporal-patterns -->
```sql
SELECT template_id
FROM clinical.template_store
WHERE content ~* 'pattern>(?=[^<]*([0-9]|Z|[-+±]hh))((yyyy?|[0-9]{4})-|(hh|[0-9]{2}):)'
   OR content ~ 'timezone_validity>1003<'
ORDER BY template_id;
```

<!-- upgrade-query: adl2-temporal-patterns -->
```sql
SELECT hrid
FROM clinical.adl2_artefact
WHERE adl ~* '\{\s*(?=[^{};]*([0-9]|Z|[-+±]hh))(?=[^{};]*(mm|dd|ss|xx|\?\?))((yyyy?|[0-9]{4})-|(hh|[0-9]{2}):)'
ORDER BY hrid;
```

Compare the values under each of these patterns with it, as the section on
[values a template no longer admits](#find-the-values-a-template-no-longer-admits) says. A value
that does not meet its pattern stays readable. Correct it with the next version of the
composition.

### Find the nodes under a name the template does not give

A template can give several nodes of one id a fixed name each, as "Street address" and
"Landmark". From the release after 6.0.0-rc20 a new version that holds a node of that id
under another name is refused.

Take the id and the names from the template, and run this for each such id. It answers the
latest version of each composition that holds such a node, and the name. Replace `ELEMENT`
by the class of the node.

```sql
SELECT e/ehr_id/value, c/uid/value, n/name/value
FROM EHR e CONTAINS COMPOSITION c CONTAINS ELEMENT n
WHERE c/archetype_details/template_id/value = 'your template id'
  AND n/archetype_node_id = 'at0004'
  AND NOT n/name/value matches {'Street address', 'Landmark'}
```

The query finds more than is refused: a node whose coded name states the right term of its
archetype in other words is accepted, and so is an entry that stands in an open slot.

An id is unique within one archetype only. Where the template uses several archetypes, name
the one that holds the node: `CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.example.v1] CONTAINS
ELEMENT n`.

### Find the nodes and compositions outside a closed list of names

From the release after v6.0.0-rc23 a new version is refused where a node, or the composition
itself, has a name outside the closed list its template gives. In an ADL 1.4 template such a
list stands below the attribute `name`, as the `<list>` of a `C_STRING` without
`<list_open>true</list_open>`.

Take the template id and the names from the template. For a node, run the query of [the nodes
under a name the template does not give](#find-the-nodes-under-a-name-the-template-does-not-give)
once for each id that has a list. For the composition itself, run this. It answers the latest
version of each composition of the template under another name, and that name:

```sql
SELECT e/ehr_id/value, c/uid/value, c/name/value
FROM EHR e CONTAINS COMPOSITION c
WHERE c/archetype_details/template_id/value = 'your template id'
  AND NOT c/name/value matches {'Discharge report', 'Transfer report'}
```

Both queries find more than is refused: a coded name that states the right term of its
archetype in other words is accepted, and so is an entry that stands in an open slot. What
they find stays readable. Correct the application that wrote the name, or the template, and
the next version of each is accepted.

### Find the templates with an internal reference

From the release after 6.0.0-rc20 the server reads the internal references of an ADL 1.4
template. Run this on the clinical database before the upgrade. It answers the templates
that hold one, and no answer means that nothing changes for you:

```sql
SELECT template_id FROM clinical.template_store WHERE content LIKE '%ARCHETYPE_INTERNAL_REF%';
```

For each of them, upload the template to an installation of the new release, a test
installation for instance. If it is accepted, the reference is right, and only the records
that do not meet it are refused. If it is refused, the answer names the reference. Then
export the template again from your modelling tool with the node itself in place of the
reference, upload it under an id of its own, and have the application name that id in what
it writes from then on. A template that no version uses can be taken away with
`ferroehr definitions delete-template` and uploaded again under its own id.

### Find the compositions a FLAT read will refuse

From 6.0.0-rc17 on, a FLAT or STRUCTURED read is answered with **406** when the
composition holds content its Web Template has no path for. A client that reads
these formats has to handle that answer, and can read canonical JSON or XML
instead. The usual such content is an archetype in an open slot.

To find it, ask which archetypes stand in the compositions of a template, on the
release you run now. Run this once for each class a slot of the template takes, so
for `CLUSTER`, and where a section or the composition itself has a slot also for
`OBSERVATION`, `EVALUATION`, `INSTRUCTION`, `ACTION`, `ADMIN_ENTRY` and `SECTION`.
Save each answer as `held-<class>.json`:

```sql
SELECT DISTINCT k/archetype_node_id
FROM EHR e CONTAINS COMPOSITION c CONTAINS CLUSTER k
WHERE c/archetype_details/template_id/value = 'your template id'
```

Save the Web Template of that template as `web-template.json`: read the template
with `Accept: application/openehr.wt+json`. This then prints the archetypes that
stand in compositions and have no node in the Web Template:

```bash
jq -rn --slurpfile template web-template.json --slurpfile held <(cat held-*.json) '
  def major: sub("(?<v>[.]v[0-9]+)[.].*$"; "\(.v)");
  [$template[] | .. | .nodeId? | strings | major] as $known
  | [$held[].rows[][0] | strings | select(contains("openEHR-")) | major] | unique[]
  | select(IN($known[]) | not)'
```

A composition with one of them will be refused. To list them, put the archetype in
the query, as `CONTAINS CLUSTER k[openEHR-EHR-CLUSTER.example.v1]`, and select
`c/uid/value`.

This finds the archetypes in slots. It does not find a value of a type the template
does not offer, a node under a name of its own (after 6.0.0-rc20 also an entry or a cluster
beside an open slot that takes its archetype), or the workflow details of an action. After the upgrade, a FLAT read of the composition itself gives the answer
for all of them.

### Find the templates that are too large

From 6.0.0-rc21 on, a template has [a largest size](templates-validation.md) once it is
compiled, and a stored template over it is answered with **422** where it is used: no
composition can be committed for it, and no composition of it can be read as FLAT or
STRUCTURED. Canonical JSON and XML of what is stored can still be read. The limits are far
above the templates we know. What can come near them is a template that repeats large
archetypes very often, or one with many nodes in many languages, or with very long names.

Find them before you upgrade: restore a copy of your database, start the new release on
the copy, and ask each stored template for its example, which needs its Web Template. This
prints the ones that have none; the answer to each says why, and one that is too large
names its limit:

```bash
for kind in adl1.4 adl2; do
  curl -fsS -H "Authorization: Bearer $TOKEN" "$BASE/definition/template/$kind" |
    jq -r '.[].template_id | @uri' |
    while read -r id; do
      curl -sS -H "Authorization: Bearer $TOKEN" -w '\n%{http_code}\n' \
        "$BASE/definition/template/$kind/$id/example" |
        tail -n 1 | grep -qx 200 || echo "$kind $id"
    done
done
```

A refused template needs a smaller version under a template id of its own: fewer
repetitions, fewer languages or shorter names. Add it before the upgrade, and let new
compositions name it.

## How long the version you pinned is supported

Plan the upgrade cadence around this:

- **Only the newest release is supported.** When a new release is
  published, every earlier release stops receiving fixes: there are no
  maintenance branches, no long-term-support line and no backports. If you are
  not on the newest release, upgrade; upgrading is free. Under the Cyber
  Resilience Act, Cadasto B.V. commits to keep publishing security fixes for at
  least five years after each release (Art 13(8)) and ships them only in the
  newest release (Art 13(10)), which every user of an earlier release may run
  under the same licence terms. Staying on an older release means running
  without the fix.
- **The 5.x line has ended with 5.7.0.** No 5.x release follows, not even for a
  security fault: fixes ship in the 6.0.0 candidates and in 6.0.0, which starts
  on a new, empty database. A
  [published advisory](https://github.com/FerroHEALTH/FerroEHR/security/advisories)
  names what you can do on 5.x.
- **A fix normally arrives as the next patch** on the current minor, so taking
  it does not oblige you to take new behaviour, but that is the usual case,
  not a promise. Where a fix is only correct alongside a behavioural change,
  the release carrying it carries the change, and the changelog entry says so.
- **A published release is never repaired in place.** Release immutability
  means the assets and the tag of a published release cannot be modified at
  all, so the remedy for any defect is a new version.
- **The Helm chart and the published crates follow their own version lines**,
  each supported only in its newest published version, which is where its
  fixes ship. A chart-only fix ships as a new chart version between server
  releases.

**The running server states the end month of the commitment.** Cadasto B.V.
keeps publishing fixed releases for at least five years after each release
(CRA Art 13(8)), and the server reads its release date from its changelog
heading at build time. The end month, the date until which fixed releases
keep coming, does not make the running release supported: a release is
supported only while it is the newest. The end month is on the boot banner (`Support` line), in the boot log, in
`ferroehr --version`, under `support` in `GET /management/info`, and under
`support` in `GET /management/status` as
`{release_date, support_ends, status}`, where `support_ends` is `YYYY-MM` and
`status` is `supported` (the commitment is still running), `ended` or
`unreleased`. Once the end month has passed,
`status` reads `ended` and the server logs a `warn` line at boot and once a day
(CRA Art 13(19)). A build of a version whose changelog heading carries no date
is not a release: it reports `unreleased` and no end month.

The server does not contact anyone to look for newer releases. To hear about
them, subscribe to the release feed
(`https://github.com/FerroHEALTH/FerroEHR/releases.atom`) and poll the
published security advisories
(`GET https://api.github.com/repos/FerroHEALTH/FerroEHR/security-advisories`).

The consequence for change control: budget for taking every release, or budget
for maintaining a fork. There is no third option, and the full policy (with
the reasoning and what to do if you need something stronger) is
[SECURITY.md](https://github.com/FerroHEALTH/FerroEHR/blob/main/SECURITY.md#supported-versions).

## Upgrading the Helm release

Migrations are **append-only** (a schema change is a new file, never an edit to
an applied one) so a rolling upgrade stays compatible with the previous schema
during the window where both versions run: additive DDL first, destructive
changes in a later release once all pods are on the new version. Keep
`replicaCount` at two or more (or `autoscaling.enabled`) and the default
PodDisruptionBudget so upgrades and node drains never fully interrupt the API;
the default `terminationGracePeriodSeconds` covers the binary's shutdown drain.
Roll back by re-pinning the prior image tag or digest.

A change anywhere under `config`, `config.files` or `secrets` changes the
`checksum/config` pod annotation, so `helm upgrade` rolls the pods for a
configuration-only change too, including a rotated secret or an edited
mounted file, both of which are read at boot and would otherwise reach the volume while
every running pod kept using the old value.

`helm uninstall` removes everything the chart created; the chart declares no
PersistentVolumeClaim, so nothing is left behind; your database, and the Secret
holding its DSN, are yours and survive.

Preview an upgrade against what you have installed with
`helm diff`, or render the new chart version and read it:

```shell
helm template ferroehr oci://ghcr.io/ferrohealth/charts/ferroehr --version 45.0.0-rc23 \
  -n ferroehr -f my-values.yaml | less
```

Working from a checkout instead, `deploy/helm/validate.sh` runs the chart's full
render gate: the helm-version pin, lint, YAML validity, the structural
Restricted-profile and selector-immutability gates, the secret-leak gate, the
values-schema probes, and the golden-render diff. It is the same gate CI runs on
every change to the chart, so a local run and a pull request agree by
construction.

### Upgrade FerroPIX and FerroBRIDGE in order

One `helm upgrade` replaces every pod of the release at about the same time. If
your release runs FerroBRIDGE or FerroPIX with real data, take the order of
[FerroBRIDGE's release page](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.50):

| Order | Product | Version |
|---|---|---|
| 1 | FerroEHR | later than 6.0.0-rc22, with every FerroBRIDGE stopped |
| 2 | FerroTERM | 0.8.6 |
| 3 | FerroBRIDGE | 0.0.50, with every earlier one stopped |
| 4 | FerroPIX | 0.0.80, with every earlier one stopped |

From 0.0.74 on, FerroPIX can answer two pseudonyms for a merged patient. FerroBRIDGE up to
0.0.43 and FerroEHR up to 6.0.0-rc16 then do not find that patient. No FerroPIX
of an earlier version may run once 0.0.79 has started. From 0.0.74 or earlier its first start
rewrites the matching fields of every record, which an earlier one cannot read. A
migration container does that before the server starts, and takes longer on a large store.

**Look at the numbers of an authoritative domain that end,** such as insurance numbers.
From FerroPIX 0.0.76 on, a last day that was sent once stands until a message states another
period. From the day after it the number no longer finds the patient, and a changed name, birth
date or sex begins a second patient who waits for a steward, unless the message states the
period sent before. This does not concern your own patient numbers in a `local` domain.

- Where a last day is no real end, such as the expiry date of a card, have the source send the
  patient unchanged with the first day of the number and no last day, and then leave the
  expiry date out.
- When a number goes on after its last day, have the source send the patient unchanged with the
  new period first, and a change after that.
- From FerroPIX 0.0.76 or 0.0.77, the first query of
  [FerroPIX's upgrade page](https://ferropix.eu/docs/operate/upgrades.html) lists the numbers that end.
  An earlier store holds no last day, so ask the source, and run the query after the update.

**FerroPIX 0.0.80 asks a data steward whose a pseudonym is.** Two patients who were one in
FerroPIX for a while shared a pseudonym, and so a record here. When they are taken apart, 0.0.80
gives each their own and asks about the shared one. The record
[is in doubt](installation/config-integrations.md#a-record-in-doubt) until the steward answers, and then
follows the answer. This concerns you when FerroEHR reads FerroPIX's feed (`[pix]`):

- **Upgrade FerroEHR first.** v6.0.0-rc22 refuses a message that gives a pseudonym to another
  patient, and the record then opens by the number of neither until somebody corrects the `PERSON`
  ([run 53039353000](https://github.com/FerroHEALTH/FerroEHR/actions/runs/53039353000)).
- **Give FerroPIX's client the `write_care_relationship` grant** before the first message, and
  then name FerroEHR's client in `subscriber_client_ids` of the pseudonym domain.
- **Count the questions the upgrade will ask,** with the query of
  [FerroPIX's upgrade page](https://ferropix.eu/docs/operate/upgrades.html), and have the steward ready that
  day. Until the answer, results of one patient can stand in the record of the other.
- **Set an alarm** on `ferropix_questions_pseudonyms_current` above 0.

**FerroPIX 0.0.79 lets a message about another person wait for a data steward.** Under your own
numbers, those of a `local` domain, 0.0.78 wrote such a message over the patient who has the
number. 0.0.79 keeps it until somebody answers **Same patient?** in FerroPIX's console, and
until then the number shows the first patient. So arrange this before you update:

- **Name the data steward,** and who answers at night and at the weekend. Without one, stay on
  0.0.78 and do what [its page](https://github.com/FerroHEALTH/FerroPIX/releases/tag/v0.0.78)
  asks for the change of the year.
- **Upgrade FerroPIX's console with the server.** This chart
  leaves it off: its values are those of [FerroPIX's chart](https://ferropix.eu/docs/operate/helm-chart.html).
- **Set an alarm** on `ferropix_questions_deaths` above 0, on `ferropix_questions_open` and on
  `ferropix_questions_oldest_age_seconds`.
- **Have your interface engine report an `AA` with the ERR code `207`.** Its message is kept
  and not yet in the index. The engine does not send it again.
- **Let one person answer in FerroPIX and in FerroBRIDGE, in FerroPIX first.** FerroBRIDGE asks
  its own operator about such a message and does not know the answer given in FerroPIX.
  "Same patient" there on a result that waits, before "one patient" in FerroPIX, files the result
  in the record of the first patient, also when it is of the second (read in the code of
  0.0.50, not tried).

[FerroPIX's upgrade page](https://ferropix.eu/docs/operate/upgrades.html) has each case, and a
query that counts how many questions to expect.

**Under a number of an authoritative domain FerroPIX refuses more messages than 0.0.77.** Since
0.0.78 a message with both another given name and another birth date is refused, and so is
a change of a patient whose number another patient had before, or that was removed once, when it
does not state the first day held. The source then sends two messages. 0.0.79 also refuses a
death with one difference, and nobody in FerroPIX is told: have somebody read the refused
messages each day. [Its release page](https://github.com/FerroHEALTH/FerroPIX/releases/tag/v0.0.79)
has the cases and what stays open.

FerroBRIDGE 0.0.50 does not run beside an earlier one either: the old replica
cannot read what the new one keeps of a letter, an allergy or a laboratory result. Kubernetes starts the new pod before it stops
the old one, so stop FerroBRIDGE yourself. Your HL7 v2 senders get no answer until
the new one is ready: check first that each of them keeps its messages and sends
them again.

FerroBRIDGE 0.0.46 and 0.0.47 answer `503` to every request about a FHIR `Patient` beside
FerroEHR 6.0.0-rc19 or later, where `annex-x` is in `[mappings] shipped` and
`[cdr] demographic` is on. Later ones do not, so upgrade the two together.

The first start of 0.0.50 migrates the state store, which from 0.0.47 or earlier takes
longer on a large one. The chart's startup probe allows an hour. If you give Helm
`--wait`, give it a `--timeout` as long. To go back you need the backup of step 2.

**From every earlier release, do these before the update:**

- **Give FerroBRIDGE the right to search patients in FerroPIX.** The scope
  `system/Patient.rs` stands in the `scope` under
  `identity_source.endpoint.credentials.oauth` of `bridge.config`, and your
  authorization server allows it. `system/Patient.cruds`, which the book's HL7 v2 example
  has, holds it already. Without it 0.0.50 answers every message that names its patient
  with `AR` and stores nothing. `ferrobridge check` says when it is missing.
- **Tell the administrator of your interface engine about more `AE` answers.** 0.0.50 holds a
  message whose given name and birth date both differ from those of the patient who has the number,
  until a person decides. The engine puts an `AE` on its error list and sends the next
  message. On an `AR` it keeps the message and repeats it.
- **Give it `system/composition-*.crud` in `bridge.cdr.oauth.scope` when letters arrive over
  HL7 v2.** 0.0.50 deletes a letter that its sender cancels.
- **When you store laboratory reports under a template of your own,** see that it
  [leaves `provider` and `other_participations` open](https://ferrobridge.eu/docs/operate/upgrades.html#templates-that-forbid-a-provider-0049)
  in a laboratory result.

From 0.0.48 or 0.0.49, go on with "Then, at a quiet moment" below.

**From 0.0.47 or earlier, in the days before, while the old FerroBRIDGE still runs,** do what
[its upgrade page](https://ferrobridge.eu/docs/operate/upgrades.html#stop-every-older-replica-0048)
lists. From 0.0.46 that includes the steps before 0.0.47, such as the OID of an authority.
These are about FerroEHR or about your values:

- **Rights.** Put `system/composition-*.crud` in `bridge.cdr.oauth.scope` when
  FerroBRIDGE stores results, visits or allergies, and allow it at your
  authorization server. FerroEHR answers `403` where the right to change or to
  delete is missing.
- **A grant with the origin `device`.** From 0.0.48 on, a result, and an allergy, that names no
  clinician is stored under the system that sent it. FerroEHR takes that only under a
  `commit_composition` grant with this origin and a `device_identifier_issuer`, beside
  the grant with the origin `relay`
  ([A system client](policy-examples.md#a-system-client)). After the grant,
  set `device_identifier_issuer` to the same issuer in the FerroBRIDGE source of each sender that
  can leave the clinician out. 0.0.46 refuses that key: from there, set it after
  the start.
- **The laboratory template.** Load `ferrobridge_laboratory_report.v1.1.0` into
  FerroEHR with the program of 0.0.50, or let FerroBRIDGE do it: set
  `store_templates: true` in the `mappings` table of `bridge.config`, with
  `system/template-*.cr` in its scope. Leave `v1.0.0` in place. Until FerroEHR holds the new one, each laboratory
  message is answered `AR`, and each FHIR read of a laboratory report `503`. If an
  access rule of yours lists the templates FerroBRIDGE may write, add this one.

**Then, at a quiet moment:**

1. Let every HL7 v2 sender of FerroBRIDGE empty its queue, and hold the senders there. Wait until
   [the state store has no work left](https://ferrobridge.eu/docs/operate/upgrades.html#stop-every-older-replica-0050):
   0.0.49 does not write down which number a merge goes into. Scale the FerroBRIDGE
   Deployment to 0 and wait until its pods are gone.
2. Back up the databases of FerroEHR and FerroPIX and of FerroBRIDGE's state store,
   and the Secrets with the keys of all three.
3. Upgrade the release with FerroPIX held at the version it runs and one replica of
   FerroBRIDGE, and wait until every pod is ready. The digest below is that of FerroPIX
   0.0.77. From 0.0.74 it is
   `sha256:7d66b5ae50e65f309ec7c676de4d786e844e414e388cd70e545d39daebe7a015`:

   ```shell
   helm upgrade ferroehr oci://ghcr.io/ferrohealth/charts/ferroehr \
     --version 45.0.0-rc23 -n ferroehr -f my-values.yaml --timeout 15m \
     --set bridge.replicaCount=1 \
     --set ferropix.image.digest=sha256:5e8a2d96057a1d7d2be0a60760a4c682bf8da724a18a890064f3a2947b12d934
   ```

4. See that `shipped_templates` in FerroBRIDGE's `/health/readiness` is not degraded,
   and run `ferrobridge check` in its pod. Scale FerroBRIDGE back if Helm did not.
5. Scale the FerroPIX Deployment to 0 and wait until its pods are gone. Now, and not
   before, name the time zone of each authoritative domain whose numbers end or change:
   `time_zone` in its `domain` entry of `ferropix.config`, such as `Europe/Amsterdam`. An
   earlier FerroPIX refuses that key.
6. Run the same command without the `--set` lines, and scale FerroPIX back if
   Helm did not. Then run `ferropix matching unconfirmed`, which lists the
   patients a steward has to look at.

In the days after, read FerroBRIDGE's failures queue. `number-of-another-person` holds a
message whose patient is not the one who has the number: ask the registration department before you say
that both are one. `clinician-not-named` says that the grant or the key of a sender is missing. For FerroPIX, have your sources send three groups
of patients again, since what an earlier release left out is not in its store: those whose
number has an end, newborns of a multiple birth, and patients who are not of normal
confidentiality. From 0.0.76 on, FerroPIX also answers a success with a warning where it left something
out: an interface engine that takes any `ERR` segment for a refusal has to read MSA-1 or ERR-4.
A number that was given to another patient before 0.0.77 is not protected from a late message
about the first one: FerroPIX's upgrade page has the queries that find such patients. The release
pages of [0.0.76](https://github.com/FerroHEALTH/FerroPIX/releases/tag/v0.0.76),
[0.0.77](https://github.com/FerroHEALTH/FerroPIX/releases/tag/v0.0.77),
[0.0.78](https://github.com/FerroHEALTH/FerroPIX/releases/tag/v0.0.78),
[0.0.79](https://github.com/FerroHEALTH/FerroPIX/releases/tag/v0.0.79) and
[0.0.80](https://github.com/FerroHEALTH/FerroPIX/releases/tag/v0.0.80) have the rest,
with the faults they know of.

What FerroBRIDGE asks of its own configuration stands on the release pages of
[0.0.44](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.44), such as
`patient_domains` of each HL7 v2 sender, of
[0.0.46](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.46), of
[0.0.47](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.47), such as the
new keys of a laboratory's source, of
[0.0.48](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.48), of
[0.0.49](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.49) and of
[0.0.50](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.50). With Docker
Compose the order is the same: stop FerroPIX and FerroBRIDGE, start the others, then
start FerroPIX.

### Check your values before you deploy them

A render that lints is not a deployment that boots. `validate.sh` never runs the
server, so it cannot see a configuration the server refuses: a missing
authentication mechanism, an `HS*` algorithm, a password hash that is not a
real Argon2id PHC string, SMART enabled without its public base URL. Every one of those renders perfectly and crash-loops the pod. The
script prints exactly which properties it does not check, on success as well as
on failure, so a green run is not mistaken for a working deployment.

The check that closes that gap runs the image against your rendered
configuration:

```shell
FERROEHR_IMAGE=ghcr.io/ferrohealth/ferroehr:6.0.0-rc23 \
  deploy/helm/ci/boot-check.sh my-values.yaml
```

It renders the chart, mounts the ConfigMap and the Secret exactly as the
Deployment does (with their real values, not placeholders) replays the
declared environment, and runs `ferroehr config check` inside the image. Point
`FERROEHR_IMAGE` at the tag you intend to deploy: the answer is specific to that
image, since a key your values carry may be newer than the server that has to
read it.

It validates configuration only; it opens no socket, so it cannot tell you the
issuer resolves, the broker is reachable or the database accepts the DSN. CI
runs the same script over every values overlay the chart ships.
